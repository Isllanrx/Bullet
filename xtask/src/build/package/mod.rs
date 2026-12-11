mod link;

use crate::check_status;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::process::Command;

pub(crate) fn release_rustflags(workspace_root: &std::path::Path) -> String {
    let mut flags: Vec<String> = vec![
        "-C".into(),
        "target-feature=+crt-static".into(),
        "-C".into(),
        "target-cpu=x86-64-v2".into(),
    ];
    if let Ok(extra) = std::env::var("RUSTFLAGS") {
        flags.extend(extra.split_whitespace().map(str::to_owned));
    }
    let cargo_home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join(".cargo")));
    if let Some(home) = cargo_home {
        flags.push(format!("--remap-path-prefix={}=cargo", home.display()));
    }
    let sysroot = Command::new("rustc")
        .args(["--print", "sysroot"])
        .current_dir(workspace_root)
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty());
    if let Some(sysroot) = sysroot {
        flags.push(format!("--remap-path-prefix={sysroot}=rust"));
    }
    flags.push(format!(
        "--remap-path-prefix={}=bullet",
        workspace_root.display()
    ));
    flags.join("\u{1f}")
}

pub(crate) fn run_package() {
    let workspace_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root")
        .to_path_buf();

    let env_ltk = std::env::var("BULLET_LTK_DIR").ok();
    let ltk_dir = resolve_ltk_dir_from(&workspace_root, env_ltk.as_deref()).unwrap_or_else(|e| {
        eprintln!("[ERROR] {e}");
        std::process::exit(1);
    });
    let linked_ltf = match ltk_dir.as_deref() {
        Some(dir) => link::LinkedLtf::link(&workspace_root, dir).unwrap_or_else(|e| {
            eprintln!("[ERROR] {e}");
            std::process::exit(1);
        }),
        None => None,
    };
    if linked_ltf.is_some() {
        println!("==> Linked private LTF bridge module into bullet-inject");
    }

    println!("==> Compiling optimized release binary...");
    let status = Command::new("cargo")
        .args(["build", "--release", "--locked"])
        .env(
            "CARGO_ENCODED_RUSTFLAGS",
            release_rustflags(&workspace_root),
        )
        .env_remove("RUSTFLAGS")
        .status()
        .expect("failed to compile release");
    if let Some(linked) = linked_ltf
        && let Err(e) = linked.restore()
    {
        eprintln!("[ERROR] {e}");
        std::process::exit(1);
    }
    check_status("cargo build --release", status);

    let candidate_paths = [
        workspace_root.join("target/x86_64-pc-windows-msvc/release/bullet.exe"),
        workspace_root.join("target/release/bullet.exe"),
    ];

    let binary_path = candidate_paths
        .iter()
        .find(|p| p.exists())
        .expect("release binary not found");

    let dist_dir = workspace_root.join("dist");
    clean_dist(&dist_dir);

    let target_dest = dist_dir.join("bullet.exe");
    std::fs::copy(binary_path, &target_dest).expect("failed to copy binary to dist/");

    let bytes = std::fs::read(&target_dest).expect("read binary");
    let hash_hex = bullet_inject::dll_validator::to_hex(&Sha256::digest(&bytes));

    let mut checksum_content = format!("{hash_hex} *bullet.exe\n");

    let relay_paths = [
        workspace_root.join("target/x86_64-pc-windows-msvc/release/bullet-relay.exe"),
        workspace_root.join("target/release/bullet-relay.exe"),
    ];
    let relay_bin = relay_paths.iter().find(|p| p.exists()).unwrap_or_else(|| {
        eprintln!("[ERROR] bullet-relay.exe was not built under target/; the package would ship without it");
        std::process::exit(1);
    });
    let relay_dest = dist_dir.join("bullet-relay.exe");
    if let Err(e) = std::fs::copy(relay_bin, &relay_dest) {
        eprintln!("[ERROR] copying {} to dist/: {e}", relay_bin.display());
        std::process::exit(1);
    }
    let bytes_relay = std::fs::read(&relay_dest).unwrap_or_else(|e| {
        eprintln!("[ERROR] reading {}: {e}", relay_dest.display());
        std::process::exit(1);
    });
    let hash_relay = bullet_inject::dll_validator::to_hex(&Sha256::digest(&bytes_relay));
    checksum_content.push_str(&format!("{hash_relay} *bullet-relay.exe\n"));
    println!(
        "  Relay:    {} ({} bytes, SHA-256: {})",
        relay_dest.display(),
        bytes_relay.len(),
        hash_relay
    );

    let tools_dest_dir = dist_dir.join("tools");
    let require_ltk = std::env::var("BULLET_REQUIRE_LTK")
        .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));

    if let Some(ltk_dir) = ltk_dir {
        println!(
            "==> Compiling private LTK bridge tools from {}...",
            ltk_dir.display()
        );
        let ltk_status = Command::new("cargo")
            .args(["build", "--release", "--locked"])
            .current_dir(&ltk_dir)
            .env("CARGO_ENCODED_RUSTFLAGS", release_rustflags(&ltk_dir))
            .env_remove("RUSTFLAGS")
            .status()
            .expect("failed to compile private LTK tools");
        check_status("cargo build --release (bullet_ltk)", ltk_status);

        std::fs::create_dir_all(&tools_dest_dir).expect("create tools directory");
        for tool in SHIPPED_TOOLS {
            let tool_candidates = [
                ltk_dir.join(format!("target/x86_64-pc-windows-msvc/release/{tool}")),
                ltk_dir.join(format!("target/release/{tool}")),
            ];
            let Some(src) = tool_candidates.iter().find(|p| p.exists()) else {
                eprintln!(
                    "[ERROR] {tool} was not built under {}/target/; the package would ship without it",
                    ltk_dir.display()
                );
                std::process::exit(1);
            };
            let dest = tools_dest_dir.join(tool);
            if let Err(e) = std::fs::copy(src, &dest) {
                let same_bytes = std::fs::read(src)
                    .ok()
                    .zip(std::fs::read(&dest).ok())
                    .is_some_and(|(a, b)| a == b);
                if !same_bytes {
                    let aside = workspace_root
                        .join("target")
                        .join(format!("stale-{}-{tool}", std::process::id()));
                    let _ = std::fs::remove_file(&aside); // ignore-ok: clear previous rotated tool
                    let rotated =
                        std::fs::rename(&dest, &aside).and_then(|()| std::fs::copy(src, &dest));
                    if let Err(rot_err) = rotated {
                        eprintln!(
                            "[ERROR] copying {} to {}: {e} (after rename retry: {rot_err})",
                            src.display(),
                            dest.display()
                        );
                        std::process::exit(1);
                    }
                }
            }
            let bytes_tool = std::fs::read(&dest).unwrap_or_else(|e| {
                eprintln!("[ERROR] reading {}: {e}", dest.display());
                std::process::exit(1);
            });
            let hash_tool = bullet_inject::dll_validator::to_hex(&Sha256::digest(&bytes_tool));
            checksum_content.push_str(&format!("{hash_tool} *tools/{tool}\n"));
            println!(
                "  Tool:     {} ({} bytes, SHA-256: {})",
                dest.display(),
                bytes_tool.len(),
                hash_tool
            );
        }
    } else if require_ltk {
        eprintln!(
            "[ERROR] BULLET_REQUIRE_LTK is set, but no private bullet_ltk repository was found"
        );
        std::process::exit(1);
    } else {
        println!(
            "  Tools:    skipped (private bullet_ltk repository not configured; public-only package)"
        );
    }

    let fallback_list = bullet_party::config::FALLBACK_RELAY_URLS
        .iter()
        .map(|u| format!("    \"{u}\""))
        .collect::<Vec<_>>()
        .join(",\n");
    let default_party_json = format!(
        "{{\n  \"relay_url\": \"{}\",\n  \"fallback_relay_urls\": [\n{}\n  ]\n}}\n",
        bullet_party::config::DEFAULT_RELAY_URL,
        fallback_list
    );
    std::fs::write(dist_dir.join("party.json"), default_party_json)
        .expect("write default party.json");
    println!(
        "  Party:    dist/party.json (default: {})",
        bullet_party::config::DEFAULT_RELAY_URL
    );

    std::fs::write(dist_dir.join("SHA256SUMS"), &checksum_content).expect("write checksum file");

    println!("\n[OK] Package created successfully in dist/!");
    println!("  Binary:   {}", target_dest.display());
    println!("  Size:     {} bytes", bytes.len());
    println!("  SHA-256:  {hash_hex}");
}

pub(crate) const SHIPPED_TOOLS: [&str; 2] = ["bullet_launcher.exe", "bullet_bridge.dll"];

pub(crate) fn resolve_ltk_dir_from(
    workspace_root: &std::path::Path,
    env_override: Option<&str>,
) -> Result<Option<PathBuf>, String> {
    if let Some(raw) = env_override {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
            return Ok(None);
        }
        let candidate = {
            let path = PathBuf::from(trimmed);
            if path.is_absolute() {
                path
            } else {
                workspace_root.join(path)
            }
        };
        if !candidate.join("Cargo.toml").is_file() {
            return Err(format!(
                "BULLET_LTK_DIR '{}' does not contain Cargo.toml",
                candidate.display()
            ));
        }
        return Ok(Some(candidate));
    }
    let private_dir = workspace_root.join(".private").join("bullet_ltk");
    if private_dir.join("Cargo.toml").is_file() {
        return Ok(Some(private_dir));
    }
    if let Some(sibling) = workspace_root.parent().map(|p| p.join("bullet_ltk")) {
        if sibling.join("Cargo.toml").is_file() {
            return Ok(Some(sibling));
        }
    }
    Ok(None)
}

pub(crate) fn clean_dist(dist_dir: &std::path::Path) {
    if !dist_dir.exists() {
        std::fs::create_dir_all(dist_dir).expect("failed to create dist directory");
        return;
    }
    let entries = std::fs::read_dir(dist_dir).unwrap_or_else(|e| fail_clean(dist_dir, &e));
    for entry in entries {
        let path = entry.unwrap_or_else(|e| fail_clean(dist_dir, &e)).path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name == "tools" || name == "library" {
            continue;
        }
        let removed = if path.is_file() {
            match std::fs::remove_file(&path) {
                Ok(()) => Ok(()),
                Err(err) => {
                    let aside = dist_dir
                        .parent()
                        .unwrap_or(dist_dir)
                        .join("target")
                        .join(format!("stale-{}-{name}", std::process::id()));
                    let _ = std::fs::remove_file(&aside); // ignore-ok: clear previous rotated dist file
                    std::fs::rename(&path, &aside).map_err(|_| err)
                }
            }
        } else if path.is_dir() && name == "installer" {
            std::fs::remove_dir_all(&path)
        } else {
            Ok(())
        };
        if let Err(e) = removed {
            fail_clean(&path, &e);
        }
    }
}

fn fail_clean(path: &std::path::Path, error: &std::io::Error) -> ! {
    eprintln!("[ERROR] cleaning {}: {error}", path.display());
    std::process::exit(1);
}

pub(crate) fn run_installer(args: &[String]) {
    let workspace_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root")
        .to_path_buf();

    if args.iter().any(|a| a == "--prebuilt") {
        for file in ["bullet.exe", "party.json"] {
            if !workspace_root.join("dist").join(file).is_file() {
                eprintln!(
                    "[ERROR] --prebuilt: dist/{file} ausente; rode `cargo xtask package` antes."
                );
                std::process::exit(1);
            }
        }
        println!("==> Using the prebuilt dist/bullet.exe");
    } else {
        run_package();
    }

    let iscc_candidates: Vec<PathBuf> = std::env::var_os("ISCC")
        .map(PathBuf::from)
        .into_iter()
        .chain(
            ["ProgramFiles(x86)", "ProgramFiles"]
                .iter()
                .filter_map(std::env::var_os)
                .map(|dir| PathBuf::from(dir).join("Inno Setup 6").join("ISCC.exe")),
        )
        .collect();

    for name in SHIPPED_TOOLS {
        if !workspace_root
            .join("dist")
            .join("tools")
            .join(name)
            .is_file()
        {
            eprintln!(
                "[ERROR] dist/tools/{name} ausente; o instalador exige o motor nativo em dist/tools."
            );
            std::process::exit(1);
        }
    }

    let Some(iscc) = iscc_candidates.iter().find(|p| p.exists()) else {
        eprintln!("[ERROR] ISCC.exe não encontrado. Instale o Inno Setup 6.");
        std::process::exit(1);
    };

    let script = workspace_root.join("installer").join("bullet.iss");
    println!("==> Building installer with {}...", iscc.display());

    let raw_version = env!("CARGO_PKG_VERSION");
    let version = raw_version.strip_suffix(".0").unwrap_or(raw_version);
    let status = Command::new(iscc)
        .arg(format!("/DMyAppVersion={version}"))
        .arg(&script)
        .status()
        .expect("failed to run ISCC");
    check_status("ISCC", status);
    println!("  Version:  {version} (display format from Cargo.toml)");

    let output = workspace_root.join(format!("dist/installer/Bullet-Setup-{version}-x64.exe"));
    match std::fs::metadata(&output) {
        Ok(meta) => println!(
            "
[OK] Installer: {} ({} bytes)",
            output.display(),
            meta.len()
        ),
        Err(e) => {
            eprintln!("[ERROR] installer not produced: {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests;
