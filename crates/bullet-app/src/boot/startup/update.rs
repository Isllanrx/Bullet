#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::time::Duration;

use bullet_app::ltk_update;
use bullet_app::self_update::{self, Offer, PendingUpdate, StagedSetup, handoff};
use bullet_app::update_check;
use bullet_core::phase::GamePhase;
use bullet_core::state::StateReceiver;
use bullet_platform::i18n;
use bullet_platform::single_instance::SingleInstanceGuard;
use bullet_platform::tray::TrayController;
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, warn};

const DISMISS_RETRY: Duration = Duration::from_millis(200);
const DISMISS_ATTEMPTS: u32 = 25;
const SETUP_POLL: Duration = Duration::from_millis(100);
const SETUP_WAIT_LIMIT: Duration = Duration::from_secs(10 * 60);

#[derive(Clone)]
pub struct UpdateOffer {
    pub tray: TrayController,
    pub state_dir: PathBuf,
    pub state_rx: StateReceiver,
    pub pending: PendingUpdate,
    pub shutdown: CancellationToken,
}

pub struct ReadyInstall {
    setup: StagedSetup,
    _held: std::fs::File,
}

pub enum Install {
    Ready(ReadyInstall),
    Discarded,
}

pub async fn offer(ctx: UpdateOffer, offer: Offer) {
    let text = i18n::text();
    let version = offer.version.to_string();
    let installed = std::env::current_exe().is_ok_and(|exe| self_update::is_installed_copy(&exe));
    if !installed {
        info!(
            version,
            "This copy was not installed by the setup; only the download page is offered"
        );
        ctx.tray.notify(
            &i18n::fill(text.update_available_title, "version", &version),
            text.update_available_body,
        );
        update_check::remember_notified(&ctx.state_dir, offer.version);
        return;
    }
    match ask(&ctx, &version).await {
        Some(true) => {}
        Some(false) => {
            info!(version, "The user declined the update");
            update_check::remember_notified(&ctx.state_dir, offer.version);
            return;
        }
        None => {
            info!(
                version,
                "The update question closed unanswered (a match started, Bullet exited or the dialog failed); it is asked again later"
            );
            return;
        }
    }
    info!(version, "The user accepted the update");
    let mut told_wait = false;
    if !wait_for_idle(&ctx, &version, &mut told_wait).await {
        return;
    }
    let downloaded = tokio::select! {
        _ = ctx.shutdown.cancelled() => return,
        downloaded = self_update::download(&offer, &ctx.state_dir) => downloaded,
    };
    let setup = match downloaded {
        Ok(setup) => setup,
        Err(e) => {
            if matches!(e, self_update::UpdateError::Untrusted(_)) {
                error!(version, error = %e, "The update failed verification and was discarded; opening the download page");
            } else {
                warn!(version, error = %e, "The update was not downloaded or failed verification; opening the download page");
            }
            ctx.tray
                .notify(text.update_failed_title, text.update_failed_body);
            if let Err(e) = bullet_platform::shell::open_web_page(&update_check::release_page()) {
                warn!(error = %e, "The download page could not be opened");
            }
            return;
        }
    };
    if !wait_for_idle(&ctx, &version, &mut told_wait).await {
        return;
    }
    info!(version, setup = %setup.path.display(), "Update verified; closing Bullet to install it");
    if let Err(e) = ctx.pending.set(setup) {
        error!(version, error = %e, "The verified update could not be handed to the installer step; Bullet stays open");
        ctx.tray
            .notify(text.update_failed_title, text.update_failed_body);
        return;
    }
    ctx.shutdown.cancel();
}

async fn ask(ctx: &UpdateOffer, version: &str) -> Option<bool> {
    let text = i18n::text();
    let title = i18n::fill(text.update_offer_title, "version", version);
    let body = i18n::fill(text.update_offer_body, "version", version);
    ask_dialog(
        ctx,
        title,
        body,
        text.update_offer_confirm.to_owned(),
        text.notice_btn_no.to_owned(),
    )
    .await
}

pub async fn offer_ltk(ctx: UpdateOffer, installed: String, latest: String) {
    let text = i18n::text();
    let title = i18n::fill(text.ltk_update_title, "latest", &latest);
    let body = i18n::fill(
        &i18n::fill(text.ltk_update_body, "latest", &latest),
        "installed",
        &installed,
    );
    match ask_dialog(
        &ctx,
        title,
        body,
        text.ltk_update_download.to_owned(),
        text.notice_btn_no.to_owned(),
    )
    .await
    {
        Some(true) => {
            info!(
                installed,
                latest, "The user chose to download the newer LTK Manager"
            );
            ltk_update::remember_notified(&ctx.state_dir, &latest);
            if let Err(e) = bullet_platform::shell::open_web_page(ltk_update::LTK_RELEASES_PAGE) {
                warn!(error = %e, "Could not open the LTK Manager download page");
            }
        }
        Some(false) => {
            info!(
                installed,
                latest, "The user declined the LTK Manager update notice"
            );
            ltk_update::remember_notified(&ctx.state_dir, &latest);
        }
        None => {
            info!(
                latest,
                "The LTK Manager update dialog closed unanswered; it will be offered later"
            );
        }
    }
}

async fn ask_dialog(
    ctx: &UpdateOffer,
    title: String,
    body: String,
    confirm: String,
    cancel: String,
) -> Option<bool> {
    let dialog_title = title.clone();
    let mut question = tokio::task::spawn_blocking(move || {
        bullet_platform::notice::ask_action(&title, &body, &confirm, &cancel)
            .unwrap_or_else(|_| bullet_platform::shell::message_box_question(&title, &body))
    });
    let mut state_rx = ctx.state_rx.clone();
    loop {
        tokio::select! {
            answer = &mut question => return match answer {
                Ok(accepted) => Some(accepted),
                Err(e) => {
                    warn!(error = %e, "The update question failed; it is asked again later");
                    None
                }
            },
            _ = ctx.shutdown.cancelled() => break,
            changed = state_rx.changed() => {
                if changed.is_err() || update_check::is_busy(state_rx.borrow().phase) {
                    break;
                }
            }
        }
    }
    for _ in 0..DISMISS_ATTEMPTS {
        if question.is_finished() || bullet_platform::shell::dismiss_question(&dialog_title) {
            break;
        }
        tokio::time::sleep(DISMISS_RETRY).await;
    }
    if tokio::time::timeout(DISMISS_RETRY * DISMISS_ATTEMPTS, question)
        .await
        .is_err()
    {
        warn!("The update question did not close; it stays open until answered");
    }
    None
}

async fn wait_for_idle(ctx: &UpdateOffer, version: &str, told: &mut bool) -> bool {
    let phase = ctx.state_rx.borrow().phase;
    if self_update::must_announce_wait(phase, *told) {
        *told = true;
        let text = i18n::text();
        info!(version, phase = ?phase, "The accepted update waits for the match to end before it installs");
        ctx.tray.notify(
            &i18n::fill(text.update_waiting_title, "version", version),
            text.update_waiting_body,
        );
    }
    wait_until(ctx, self_update::can_install).await
}

async fn wait_until(ctx: &UpdateOffer, ready: fn(GamePhase) -> bool) -> bool {
    let mut state_rx = ctx.state_rx.clone();
    while !ready(state_rx.borrow_and_update().phase) {
        tokio::select! {
            _ = ctx.shutdown.cancelled() => return false,
            changed = state_rx.changed() => {
                if changed.is_err() {
                    return false;
                }
            }
        }
    }
    true
}

pub fn prepare_install(pending: &PendingUpdate) -> Option<Install> {
    let setup = pending.take()?;
    match self_update::open_verified(&setup) {
        Ok(held) => {
            info!(setup = %setup.path.display(), "Starting the installer; it closes this process and opens the new version");
            Some(Install::Ready(ReadyInstall { setup, _held: held }))
        }
        Err(e) => {
            error!(error = %e, "The downloaded installer no longer matches the signed release; it is not run and Bullet reopens");
            Some(Install::Discarded)
        }
    }
}

pub fn run_installer(install: Option<Install>, instance_guard: Option<SingleInstanceGuard>) {
    let Some(install) = install else {
        return;
    };
    drop(instance_guard);
    let Install::Ready(install) = install else {
        relaunch();
        return;
    };
    let mut command = std::process::Command::new(&install.setup.path);
    command.args(self_update::SILENT_INSTALL);
    let install_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf));
    let setup_log_file = setup_log_path(install.setup.version);
    let extra_args = handoff::installer_args(install_dir.as_deref(), setup_log_file.as_deref());
    #[cfg(windows)]
    for arg in &extra_args {
        command.raw_arg(arg);
    }
    let setup_started = || {
        setup_log_file
            .as_deref()
            .map(|log| handoff::log_shows_setup_start(log).unwrap_or(false))
    };
    let setup_log = setup_log_file.as_ref().map_or_else(
        || String::from("%TEMP%\\Setup Log <date> #<n>.txt"),
        |log| log.display().to_string(),
    );
    let marker = match handoff::begin(&install.setup, &setup_log) {
        Ok(marker) => Some(marker),
        Err(e) => {
            warn!(error = %e, "The update handoff was not recorded; the next start cannot confirm the update");
            None
        }
    };
    let started = std::time::Instant::now();
    let setup_path = install.setup.path.display();
    let spawned = command.spawn();
    let followed = spawned.is_ok();
    let wait = match spawned {
        Ok(mut child) => {
            info!(
                pid = child.id(),
                setup = %setup_path,
                args = %format!("{} {}", self_update::SILENT_INSTALL.join(" "), extra_args.join(" ")),
                setup_log,
                "Installer started; Bullet waits until the setup takes over"
            );
            let clock = handoff::WaitClock {
                poll: SETUP_POLL,
                limit: SETUP_WAIT_LIMIT,
                elapsed: || started.elapsed(),
            };
            handoff::wait_for_setup(|| child.try_wait(), || setup_started() == Some(true), clock)
        }
        Err(e) => {
            error!(error = %e, setup = %setup_path, "The installer could not be started; Bullet reopens");
            handoff::SetupWait::Exited(Err(e))
        }
    };
    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let ran = match wait {
        handoff::SetupWait::TookOver => Some(true),
        _ => setup_started(),
    };
    match &wait {
        handoff::SetupWait::TookOver => info!(
            elapsed_ms,
            setup_log,
            "The setup took over; Bullet exits so it can replace the files, and the setup reopens Bullet"
        ),
        handoff::SetupWait::Exited(Ok(status)) if status.success() => {
            info!(
                elapsed_ms,
                setup_log, "Installer finished without closing Bullet"
            );
        }
        handoff::SetupWait::Exited(Ok(status)) => warn!(
            exit_code = status.code(),
            elapsed_ms,
            setup = %setup_path,
            setup_log,
            setup_ran = ?ran,
            "The installer stopped before updating, or Windows permission was declined"
        ),
        handoff::SetupWait::Exited(Err(e)) if followed => {
            warn!(error = %e, elapsed_ms, setup = %setup_path, "The installer could not be followed after it started; Bullet reopens");
        }
        handoff::SetupWait::Exited(Err(_)) => {}
        handoff::SetupWait::TimedOut => warn!(
            elapsed_ms,
            setup = %setup_path,
            setup_log,
            "The installer neither took over nor finished within 10 minutes; Bullet exits without reopening itself and leaves the setup running"
        ),
    }
    if handoff::parent_relaunches(&wait, ran) {
        if let Some(marker) = marker
            && let Err(e) = std::fs::remove_file(&marker)
        {
            debug!(path = %marker.display(), error = %e, "The update handoff was not removed after a failed install");
        }
        relaunch();
    }
}

fn setup_log_path(version: update_check::Version) -> Option<PathBuf> {
    let prepared = bullet_platform::paths::logs_dir()
        .map_err(|e| e.to_string())
        .and_then(|dir| handoff::prepare_setup_log(&dir, version));
    match prepared {
        Ok(log) => Some(log),
        Err(e) => {
            warn!(error = %e, "The setup log cannot be written to the logs folder; the installer writes it to the temp folder");
            None
        }
    }
}

fn relaunch() {
    if let Err(e) = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).spawn())
    {
        warn!(error = %e, "Bullet could not reopen itself after the update; open it from the Start menu");
    }
}
