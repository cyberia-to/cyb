//! Subprocess dispatch checks use isolated HOME/PATH and no real custody.
#![cfg(unix)]
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    process::{Command, Output, Stdio},
};

struct Fixture {
    directory: tempfile::TempDir,
}
impl Fixture {
    fn new() -> Self {
        let fixture = Self {
            directory: tempfile::tempdir().unwrap(),
        };
        fs::create_dir(fixture.home()).unwrap();
        fs::create_dir(fixture.bin()).unwrap();
        fixture
    }
    fn home(&self) -> std::path::PathBuf {
        self.directory.path().join("home")
    }
    fn bin(&self) -> std::path::PathBuf {
        self.directory.path().join("bin")
    }
    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_cy"));
        command
            .env("HOME", self.home())
            .env("PATH", self.bin())
            .env("CYBER_ROOT", self.directory.path().join("sources"))
            .env("CYB_DEVICE", "dispatch-test");
        command
    }
    fn run(&self, args: &[&str]) -> Output {
        self.command().args(args).output().unwrap()
    }
    fn stub(&self, name: &str, body: &str) {
        let path = self.bin().join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fn untouched(&self) {
        assert_eq!(fs::read_dir(self.home()).unwrap().count(), 0);
    }
}
fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}
fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

#[test]
fn runtime_dispatch_preserves_arguments_and_exit_status_without_opening_graph() {
    let f = Fixture::new();
    f.stub("neuron-runtime", "printf '<%s>\\n' \"$@\"; exit 37");
    let out = f.run(&["neuron-runtime", "run", "two words", "", "literal'\"$()`"]);
    assert_eq!(out.status.code(), Some(37));
    assert_eq!(stdout(&out), "<run>\n<two words>\n<>\n<literal'\"$()`>\n");
    f.untouched();
}

#[test]
fn registered_alias_and_success_status_are_preserved() {
    let f = Fixture::new();
    f.stub("cg", "printf 'alias:%s\\n' \"$1\"");
    let out = f.run(&["cg", "hello world"]);
    assert!(out.status.success());
    assert_eq!(stdout(&out), "alias:hello world\n");
    f.untouched();
}

#[test]
fn missing_unexecutable_and_signalled_tools_fail_with_distinct_codes() {
    let f = Fixture::new();
    let missing = f.run(&["neuron-runtime"]);
    assert_eq!(missing.status.code(), Some(127));
    assert!(stderr(&missing).contains("cy install neuron-runtime"));
    fs::write(f.bin().join("neuron-runtime"), b"not executable").unwrap();
    assert_eq!(f.run(&["neuron-runtime"]).status.code(), Some(126));
    f.stub("neuron-runtime", "kill -TERM $$");
    assert_eq!(f.run(&["neuron-runtime"]).status.code(), Some(143));
    f.untouched();
}

#[test]
fn unknown_commands_never_execute_path_program_or_open_graph() {
    let f = Fixture::new();
    f.stub("unregistered", "printf 'must not execute\\n'");
    for args in [
        &["unregistered"][..],
        &["--bad-option"][..],
        &["install", "unregistered"][..],
    ] {
        let out = f.run(args);
        assert!(!out.status.success());
        assert!(!stdout(&out).contains("must not execute"));
        assert!(stderr(&out).contains(if args[0] == "install" {
            "not a registered tool"
        } else {
            "unknown:"
        }));
        f.untouched();
    }
}

#[test]
fn help_and_registry_distinguish_runtime_from_robot_attachments_without_custody() {
    let f = Fixture::new();
    let out = f.run(&["help"]);
    assert!(out.status.success());
    let text = stdout(&out);
    assert!(text.contains("neuron [list | create"));
    assert!(text.contains("neuron-runtime [args…]"));
    assert!(text.contains("standalone neuron executable"));
    for name in ["tools", "deps"] {
        let out = f.run(&[name]);
        assert!(out.status.success());
        assert!(stdout(&out).contains("neuron-runtime"));
        assert!(stdout(&out).contains("robot attachments: cy neuron"));
    }
    f.untouched();
}

#[test]
fn robot_neuron_builtin_does_not_dispatch_to_external_neuron() {
    let f = Fixture::new();
    f.stub("neuron", "printf 'external-neuron\\n'; exit 88");
    f.stub("neuron-runtime", "printf 'external-runtime\\n'; exit 89");
    let out = f.run(&["neuron", "--json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let robot: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(robot["attachments"].as_array().unwrap().is_empty());
    assert!(!f.home().join("cyb/mnemonic").exists());
    assert!(!f.home().join("cyb/keys").exists());
}

#[test]
fn install_runtime_builds_neuron_cli_and_links_actual_neuron_binary() {
    let f = Fixture::new();
    let source = f.directory.path().join("sources/neuron");
    let target = source.join("target/release/neuron");
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(&target, b"#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();
    f.stub("cargo", "printf '%s\\n' \"$PWD\" \"$@\"");
    let out = f.run(&["install", "neuron-runtime"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains(source.to_str().unwrap()));
    assert!(text.contains("build\n--release\n-p\nneuron-cli\n"));
    assert_eq!(
        fs::read_link(f.home().join(".cargo/bin/neuron-runtime")).unwrap(),
        target
    );
    assert!(!f.home().join("cyb").exists());
    // A real child failure must also reach the installation caller.
    f.stub("cargo", "exit 51");
    assert!(!f.run(&["install", "neuron-runtime"]).status.success());
    fs::remove_file(&target).unwrap();
    f.stub("cargo", "exit 0");
    let missing = f.run(&["install", "neuron-runtime"]);
    assert!(!missing.status.success());
    assert!(stderr(&missing).contains("build did not produce"));
}

#[test]
fn repl_survives_tool_failures_without_selected_neuron() {
    let f = Fixture::new();
    f.stub("neuron-runtime", "printf 'runtime:%s\\n' \"$1\"; exit 37");
    let mut child = f
        .command()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(
            b"neuron-runtime 'first value'\nnox\nunregistered\nhelp\nneuron-runtime last\nquit\n",
        )
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let text = stdout(&out);
    assert!(text.contains("runtime:first value"));
    assert!(text.contains("runtime:last"));
    assert!(text.contains("standalone neuron executable"));
    let errors = stderr(&out);
    assert!(errors.contains("neuron-runtime: exited with status 37"));
    assert!(errors.contains("nox: exited with status 127"));
    assert!(errors.contains("unknown: unregistered"));
    assert!(!errors.contains("no selected native attachment"));
    assert!(!f.home().join("cyb/mnemonic").exists());
}
