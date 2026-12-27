use std::path::{Path, PathBuf};
use std::process::Command;

mod checks;
#[cfg(test)]
mod tests;

const USAGE: &str = "usage: cargo xtask patch-check [--root <game>]";

struct Probe {
    name: &'static str,
    command: &'static str,
    under: &'static [&'static str],
    args: &'static [&'static str],
    summary: &'static str,
}

const PROBES: [Probe; 2] = [
    Probe {
        name: "WAD version and entry types",
        command: "wad-types",
        under: &["DATA", "FINAL"],
        args: &[],
        summary: "WADs:",
    },
    Probe {
        name: "skin generation",
        command: "wadalign-probe",
        under: &[],
        args: &["Lux:7", "Zed:13"],
        summary: "",
    },
];

pub fn run_patch_check(args: &[String]) {
    let root = match args {
        [] => crate::game_dir(),
        [flag, dir] if flag == "--root" => Some(PathBuf::from(dir)),
        _ => {
            println!("{USAGE}");
            std::process::exit(2);
        }
    };
    let Some(game) = root else {
        return;
    };
    let game = bullet_platform::paths::normalize_game_dir(&game).unwrap_or(game);
    let mut failed = 0usize;
    let mut report = |name: &str, result: Result<String, String>| match result {
        Ok(detail) => println!("[OK] {name}: {detail}"),
        Err(reason) => {
            failed += 1;
            println!("[FAIL] {name}: {reason}");
        }
    };
    for probe in &PROBES {
        report(probe.name, run_probe(probe, &game));
    }
    let champions = checks::champions(&game);
    report("BIN version", checks::bin_version(&champions));
    report("sound bank version", checks::bank_version(&champions));
    report(
        "champion and skin names",
        checks::names(
            &champions,
            &checks::tabled_skins(),
            &checks::tabled_records(),
        ),
    );
    println!(
        "Slow and not run here: cargo xtask skin-audit (every skin and chroma), prop-roundtrip, mesh-roundtrip"
    );
    if failed > 0 {
        std::process::exit(1);
    }
}

fn run_probe(probe: &Probe, game: &Path) -> Result<String, String> {
    let root = probe
        .under
        .iter()
        .fold(game.to_path_buf(), |dir, part| dir.join(part));
    let output = std::env::current_exe()
        .and_then(|exe| {
            Command::new(exe)
                .arg(probe.command)
                .arg("--root")
                .arg(root)
                .args(probe.args)
                .output()
        })
        .map_err(|e| format!("could not run cargo xtask {}: {e}", probe.command))?;
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let headline = headline(&text, probe.summary, output.status.success());
    if output.status.success() {
        Ok(headline)
    } else {
        Err(format!(
            "{headline} (details: cargo xtask {})",
            probe.command
        ))
    }
}

fn headline(text: &str, summary: &str, passed: bool) -> String {
    const FAILURES: [&str; 5] = ["[FAIL]", "UNPLACED", "nao abriu", "[ERRO", "panicked"];
    let lines = || text.lines().map(str::trim).filter(|line| !line.is_empty());
    let marked = || {
        (!summary.is_empty())
            .then(|| lines().find(|line| line.contains(summary)))
            .flatten()
    };
    let found = if passed {
        marked().or(Some("passed"))
    } else {
        lines()
            .find(|line| FAILURES.iter().any(|mark| line.contains(mark)))
            .or_else(marked)
            .or_else(|| lines().next_back())
    };
    found.unwrap_or("failed without output").to_owned()
}
