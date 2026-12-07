use std::{fs, process::Command};

fn project() -> nexa_testkit::TempDir {
    let root = nexa_testkit::TempDir::new("nexa-version-project");
    fs::write(
        root.join("nexa.config.nx"),
        "config { app: VersionFixture }\n",
    )
    .expect("write project config");
    root
}

#[test]
fn first_command_pins_an_existing_unpinned_project() {
    let project = project();
    let nexahome = nexa_testkit::TempDir::new("nexa-version-home");
    let output = Command::new(env!("CARGO_BIN_EXE_nexa"))
        .arg("--version")
        .current_dir(project.path())
        .env("NEXA_HOME", nexahome.path())
        .env("NEXA_TOOLCHAIN_ENABLE", "1")
        .output()
        .expect("run Nexa version command");

    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        fs::read_to_string(project.join(".nexa-version")).expect("project pin"),
        format!("{}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn malformed_project_pin_fails_without_falling_back() {
    let project = project();
    let nexahome = nexa_testkit::TempDir::new("nexa-version-home");
    fs::write(project.join(".nexa-version"), "0.3\n").expect("write malformed pin");
    let output = Command::new(env!("CARGO_BIN_EXE_nexa"))
        .arg("--version")
        .current_dir(project.path())
        .env("NEXA_HOME", nexahome.path())
        .env("NEXA_TOOLCHAIN_ENABLE", "1")
        .output()
        .expect("run Nexa version command");

    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("expected exact MAJOR.MINOR.PATCH"),
        "{output:?}"
    );
    assert_eq!(
        fs::read_to_string(project.join(".nexa-version")).expect("original project pin"),
        "0.3\n"
    );
}

#[test]
fn update_help_does_not_query_or_modify_toolchains() {
    let nexahome = nexa_testkit::TempDir::new("nexa-version-home");
    let output = Command::new(env!("CARGO_BIN_EXE_nexa"))
        .args(["update", "--help"])
        .env("NEXA_HOME", nexahome.path())
        .output()
        .expect("run update help");

    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("Usage: nexa update"));
    assert!(!nexahome.join("default-version").exists());
}
