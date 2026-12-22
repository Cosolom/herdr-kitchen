//! CLI entries the reload script relies on. They run the built binary, so they must never
//! open a ledger (an old exe would then refuse the migrated one).

use std::process::Command;

fn kitchen() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_kitchen"));
    for k in [
        "KITCHEN_HOME",
        "KITCHEN_STATE_DIR",
        "HERDR_SOCKET_PATH",
        "HERDR_SESSION",
        "HERDR_PANE_ID",
    ] {
        c.env_remove(k);
    }
    c
}

#[test]
fn state_dir_prints_the_resolved_dir_without_opening_the_ledger() {
    let home = tempfile::tempdir().unwrap();
    let out = kitchen()
        .arg("state-dir")
        .env("KITCHEN_HOME", home.path())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let printed = String::from_utf8(out.stdout).unwrap();
    assert_eq!(
        printed.trim(),
        home.path().join(".state").display().to_string()
    );
    assert!(
        !home.path().join(".state").exists(),
        "no ledger, no state dir created"
    );

    let state = home.path().join("custom");
    let out = kitchen()
        .arg("state-dir")
        .env("KITCHEN_HOME", home.path())
        .env("KITCHEN_STATE_DIR", &state)
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        state.display().to_string()
    );
}

#[test]
fn bus_lock_reports_the_lock_of_this_state_dir() {
    // The first reload uses it to see the old bus exit, without opening (and migrating) the ledger.
    let home = tempfile::tempdir().unwrap();
    let state = home.path().join("st");
    let run = || {
        let out = kitchen()
            .arg("bus-lock")
            .env("KITCHEN_HOME", home.path())
            .env("KITCHEN_STATE_DIR", &state)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    assert_eq!(run(), "free");
    let held = kitchen::bus::acquire_lock(&state.join("bus.lock")).unwrap();
    assert_eq!(run(), "held");
    drop(held);
    assert_eq!(run(), "free");
    assert!(!state.join("ledger.sqlite").exists());
}

#[test]
fn shutdown_is_a_subcommand() {
    // The reload script probes `shutdown --help` to tell a new installed exe from an old one.
    let out = kitchen().args(["shutdown", "--help"]).output().unwrap();
    assert!(out.status.success());
    let out = kitchen()
        .args(["no-such-command", "--help"])
        .output()
        .unwrap();
    assert!(!out.status.success());
}
