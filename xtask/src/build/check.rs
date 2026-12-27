use crate::adr008::run_adr008_check;
use crate::lint::file_size::run_file_size_check;
use crate::{check_status, comments};
use std::process::Command;

pub(crate) fn run_check(args: &[String]) {
    match args.first().map(String::as_str) {
        None => {
            run_lint();
            run_tests();
        }
        Some("lint") => run_lint(),
        Some("test") => run_tests(),
        Some(other) => {
            eprintln!("[ERROR] check: unknown part '{other}'; use lint, test or nothing for both.");
            std::process::exit(2);
        }
    }

    println!("\n[OK] All requested checks passed with 100% success!");
}

fn run_lint() {
    println!(
        "==> Step 0/6: Error-handling sweep (every discarded Result justified), no comments in code and no code file over 400 lines..."
    );
    run_adr008_check();
    comments::run(&[]);
    run_file_size_check();

    println!("==> Step 1/6: Checking formatting (cargo fmt)...");
    let status = Command::new("cargo")
        .args(["fmt", "--all", "--", "--check"])
        .status()
        .expect("failed to execute cargo fmt");
    check_status("cargo fmt", status);

    println!("==> Step 2/6: Running clippy (cargo clippy -D warnings)...");
    let status = Command::new("cargo")
        .args([
            "clippy",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ])
        .status()
        .expect("failed to execute cargo clippy");
    check_status("cargo clippy", status);

    println!(
        "==> Step 3/6: Running clippy on the opt-in ltk feature (cargo clippy --features ltk -D warnings)..."
    );
    let status = Command::new("cargo")
        .args([
            "clippy",
            "-p",
            "bullet-inject",
            "-p",
            "bullet-app",
            "--all-targets",
            "--features",
            "ltk",
            "--",
            "-D",
            "warnings",
        ])
        .status()
        .expect("failed to execute cargo clippy --features ltk");
    check_status("cargo clippy --features ltk", status);
}

fn run_tests() {
    println!("==> Step 4/6: Running workspace test suite (cargo test)...");
    let status = Command::new("cargo")
        .args(["test", "--workspace"])
        .status()
        .expect("failed to execute cargo test");
    check_status("cargo test", status);

    println!("==> Step 5/6: Running the opt-in ltk provider tests (cargo test --features ltk)...");
    let status = Command::new("cargo")
        .args([
            "test",
            "-p",
            "bullet-inject",
            "--lib",
            "--features",
            "ltk",
            "provider::",
        ])
        .status()
        .expect("failed to execute cargo test --features ltk");
    check_status("cargo test --features ltk", status);
}
