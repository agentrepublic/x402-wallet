//! Calls of the built binary: `init`, `address` and the wallet key.

mod common;

use std::fs;
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::{BINARY, Call, PROXY_VARIABLES, Scratch, check_output, command, run_command};
use serde_json::Value;

const KEY_ENV: &str = "X402_WALLET_KEY";

/// Publicly known development keys of the local test node `anvil`
/// (Foundry), with their addresses as Foundry lists them. They never hold
/// real funds. The addresses are not computed by this program.
const KNOWN_PAIRS: [(&str, &str); 2] = [
    (
        "ac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80",
        "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266",
    ),
    (
        "59c6995e998f97a5a0044966f0945389dc9e86dae88c7a8412f4603b6b78690d",
        "0x70997970C51812dc3A010C7d01b50e0d17dc79C8",
    ),
];

/// The order of the secp256k1 curve; this number and above are not keys.
const CURVE_ORDER: &str = "fffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141";

/// A command of the binary with `--home` and without the key variable,
/// unless `key` gives its value.
fn wallet(command: &str, home: &Path, key: Option<&str>) -> Command {
    let mut process = Command::new(BINARY);
    process.arg(command).arg("--home").arg(home);
    process.env_remove(KEY_ENV);
    if let Some(key) = key {
        process.env(KEY_ENV, key);
    }
    process
}

fn call(command: &str, home: &Path, key: Option<&str>) -> Call {
    run_command(&mut wallet(command, home, key))
}

/// The same call, started by a shell that first sets `umask`.
fn call_with_umask(umask: &str, command: &str, home: &Path) -> Call {
    let mut process = Command::new("sh");
    process
        .args(["-c", &format!("umask {umask} && exec \"$0\" \"$@\"")])
        .arg(BINARY)
        .arg(command)
        .arg("--home")
        .arg(home)
        .env_remove(KEY_ENV);
    run_command(&mut process)
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path)
        .expect("the path exists")
        .permissions()
        .mode()
        & 0o777
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("the mode is set");
}

fn warning_codes(call: &Call) -> Vec<String> {
    call.envelope["warnings"]
        .as_array()
        .expect("warnings is an array")
        .iter()
        .map(|warning| warning["code"].as_str().unwrap().to_owned())
        .collect()
}

fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("the directory is readable")
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// Checks the text that `init` writes: `0x`, 64 lowercase digits, newline.
fn check_key_file_text(text: &str) {
    let digits = text
        .strip_prefix("0x")
        .and_then(|rest| rest.strip_suffix('\n'))
        .unwrap_or_else(|| panic!("unexpected key file layout: {} bytes", text.len()));
    assert_eq!(digits.len(), 64);
    assert!(
        digits
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    );
}

#[test]
fn init_then_address_report_the_same_new_wallet() {
    let scratch = Scratch::new("user-path");
    let home = scratch.home("wallet");
    let init = call("init", &home, None);
    let data = init.data();
    assert_eq!(data["created"], true);
    assert_eq!(data["key_source"], "file");
    assert_eq!(data["home"], home.to_str().unwrap());
    let address = data["address"].as_str().unwrap().to_owned();
    assert!(
        address.starts_with("0x") && address.len() == 42,
        "{address}"
    );

    let shown = call("address", &home, None);
    assert_eq!(shown.data()["address"], address.as_str());
    assert_eq!(shown.data()["key_source"], "file");
    assert_eq!(shown.data()["home"], home.to_str().unwrap());
    assert!(shown.data().get("created").is_none());
    assert_eq!(
        shown.data()["networks"],
        serde_json::json!([
            {
                "network": "eip155:8453",
                "chain_id": 8453,
                "usdc": "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"
            },
            {
                "network": "eip155:84532",
                "chain_id": 84532,
                "usdc": "0x036CbD53842c5426634e7929541eC2318f3dCF7e"
            }
        ])
    );
    assert_eq!(
        shown.data()["funding_note"],
        "Send only USDC on Base. ETH is not needed."
    );
    assert_eq!(entries(&home), ["key"]);
    check_key_file_text(&fs::read_to_string(home.join("key")).unwrap());

    // The key file holds the key of that address.
    let text = fs::read_to_string(home.join("key")).unwrap();
    let by_variable = call("address", &scratch.home("empty"), Some(&text));
    assert_eq!(by_variable.data()["address"], address.as_str());

    // Another wallet gets another key.
    let other = call("init", &scratch.home("other"), None);
    assert_ne!(other.data()["address"], address.as_str());
}

#[test]
fn init_creates_a_private_directory_and_key_file_under_any_umask() {
    let scratch = Scratch::new("umask");
    for umask in ["000", "022", "077", "277"] {
        let home = scratch.home(&format!("wallet-{umask}"));
        let call = call_with_umask(umask, "init", &home);
        assert_eq!(call.data()["created"], true, "umask {umask}");
        assert_eq!(mode(&home), 0o700, "directory, umask {umask}");
        assert_eq!(mode(&home.join("key")), 0o600, "key file, umask {umask}");
        assert!(warning_codes(&call).is_empty(), "umask {umask}");
    }
}

#[test]
fn repeated_init_keeps_the_key() {
    let scratch = Scratch::new("repeat");
    let home = scratch.home("wallet");
    let first = call("init", &home, None);
    let before = fs::read(home.join("key")).unwrap();
    let second = call("init", &home, None);
    assert_eq!(second.data()["created"], false);
    assert_eq!(second.data()["address"], first.data()["address"]);
    assert_eq!(fs::read(home.join("key")).unwrap(), before);
}

#[test]
fn concurrent_init_creates_exactly_one_key() {
    const PROCESSES: usize = 8;
    const ROUNDS: usize = 20;
    let scratch = Scratch::new("concurrent");
    for round in 0..ROUNDS {
        let home = scratch.home(&format!("wallet-{round}"));
        let go = scratch.0.join(format!("go-{round}"));
        // Each shell waits for the start file, so that all processes start
        // `init` at nearly the same moment.
        let children: Vec<_> = (0..PROCESSES)
            .map(|_| {
                Command::new("sh")
                    .args([
                        "-c",
                        "while [ ! -e \"$1\" ]; do :; done; shift; exec \"$@\"",
                        "sh",
                    ])
                    .arg(&go)
                    .arg(BINARY)
                    .args(["init", "--home"])
                    .arg(&home)
                    .env_remove(KEY_ENV)
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .expect("the shell starts")
            })
            .collect();
        fs::write(&go, "").unwrap();
        let calls: Vec<Call> = children
            .into_iter()
            .map(|child| check_output(child.wait_with_output().unwrap()))
            .collect();

        let addresses: Vec<&Value> = calls.iter().map(|call| &call.data()["address"]).collect();
        assert!(
            addresses.iter().all(|address| *address == addresses[0]),
            "round {round}: {addresses:?}"
        );
        let created = calls
            .iter()
            .filter(|call| call.data()["created"] == true)
            .count();
        assert_eq!(created, 1, "round {round}");
        assert_eq!(entries(&home), ["key"], "round {round}");
        check_key_file_text(&fs::read_to_string(home.join("key")).unwrap());
        assert_eq!(
            call("address", &home, None).data()["address"],
            *addresses[0]
        );
    }
}

#[test]
fn key_variable_wins_over_the_key_file() {
    let scratch = Scratch::new("variable");
    let home = scratch.home("wallet");
    let from_file = call("init", &home, None).data()["address"].clone();
    let file_before = fs::read(home.join("key")).unwrap();
    let (key, expected) = KNOWN_PAIRS[0];
    for command in ["address", "init"] {
        let call = call(command, &home, Some(key));
        assert_eq!(call.data()["address"], expected, "{command}");
        assert_eq!(call.data()["key_source"], "env", "{command}");
        assert_ne!(call.data()["address"], from_file, "{command}");
    }
    assert_eq!(fs::read(home.join("key")).unwrap(), file_before);

    // With the variable set, `init` creates neither the directory nor a file.
    let fresh = scratch.home("fresh");
    let init = call("init", &fresh, Some(key));
    assert_eq!(init.data()["created"], false);
    assert_eq!(init.data()["key_source"], "env");
    assert!(!fresh.exists());
}

#[test]
fn addresses_match_known_key_pairs_in_every_accepted_form() {
    let scratch = Scratch::new("known");
    for (key, expected) in KNOWN_PAIRS {
        let forms = [
            key.to_owned(),
            format!("0x{key}"),
            format!("  0x{}\n", key.to_uppercase()),
        ];
        for form in &forms {
            let by_variable = call("address", &scratch.home("none"), Some(form));
            assert_eq!(by_variable.data()["address"], expected, "variable {form:?}");

            let home = scratch.home("file");
            fs::create_dir_all(&home).unwrap();
            set_mode(&home, 0o700);
            fs::write(home.join("key"), form).unwrap();
            set_mode(&home.join("key"), 0o600);
            let by_file = call("address", &home, None);
            assert_eq!(by_file.data()["address"], expected, "file {form:?}");
            assert_eq!(by_file.data()["key_source"], "file");
        }
    }
}

#[test]
fn invalid_key_variable_is_refused_without_falling_back_to_the_file() {
    let scratch = Scratch::new("invalid");
    let home = scratch.home("wallet");
    call("init", &home, None);
    let zero = "0".repeat(64);
    let values = [
        String::new(),
        "   ".to_owned(),
        "ab".repeat(31) + "a",
        "ab".repeat(32) + "a",
        "ab".repeat(31) + "ag",
        zero.clone(),
        format!("0x{zero}"),
        CURVE_ORDER.to_owned(),
        format!("0x{}", CURVE_ORDER.to_uppercase()),
    ];
    for value in &values {
        for command in ["address", "init"] {
            let call = call(command, &home, Some(value));
            assert_eq!(call.error()["code"], "INVALID_KEY", "{command} {value:?}");
        }
        let fresh = scratch.home("fresh");
        call("init", &fresh, Some(value));
        assert!(!fresh.exists(), "{value:?}");
    }
}

#[test]
fn invalid_key_file_is_refused_and_kept() {
    let scratch = Scratch::new("invalid-file");
    let home = scratch.home("wallet");
    fs::create_dir_all(&home).unwrap();
    set_mode(&home, 0o700);
    let text = format!("0x{CURVE_ORDER}\n");
    fs::write(home.join("key"), &text).unwrap();
    set_mode(&home.join("key"), 0o600);
    for command in ["address", "init"] {
        let call = call(command, &home, None);
        assert_eq!(call.error()["code"], "INVALID_KEY", "{command}");
    }
    assert_eq!(fs::read_to_string(home.join("key")).unwrap(), text);
}

/// Whether `text` contains `digits` in lower or upper case.
fn contains_key(text: &str, digits: &str) -> bool {
    text.contains(&digits.to_lowercase()) || text.contains(&digits.to_uppercase())
}

/// Checks that no output of `call` and no file under `home` other than the
/// key file contains `digits`; the files of subdirectories are read too.
fn check_not_printed(call: &Call, home: &Path, digits: &str, what: &str) {
    assert!(!contains_key(&call.stdout, digits), "stdout: {what}");
    assert!(!contains_key(&call.stderr, digits), "stderr: {what}");
    if home.is_dir() {
        let mut pending = vec![home.to_path_buf()];
        while let Some(dir) = pending.pop() {
            for name in entries(&dir) {
                let path = dir.join(&name);
                if path == home.join("key") {
                    continue;
                }
                if path.is_dir() {
                    pending.push(path);
                    continue;
                }
                let content = fs::read(&path).unwrap();
                let content = String::from_utf8_lossy(&content);
                assert!(
                    !contains_key(&content, digits),
                    "file {}: {what}",
                    path.display()
                );
            }
        }
    }
}

#[test]
fn key_is_never_printed() {
    let scratch = Scratch::new("secret");

    // A key that this program created.
    let home = scratch.home("wallet");
    let calls = [
        call("init", &home, None),
        call("init", &home, None),
        call("address", &home, None),
    ];
    let text = fs::read_to_string(home.join("key")).unwrap();
    let digits = text.trim().trim_start_matches("0x");
    // Control: the search finds the key where it is.
    assert!(contains_key(&text, digits));
    for (number, call) in calls.iter().enumerate() {
        check_not_printed(call, &home, digits, &format!("created key, call {number}"));
    }

    // A key from the variable, valid and invalid.
    let (key, _) = KNOWN_PAIRS[1];
    let invalid = &key[..63];
    for command in ["init", "address"] {
        for value in [key.to_owned(), format!("0x{key}")] {
            let call = call(command, &home, Some(&value));
            assert!(call.is_ok());
            check_not_printed(&call, &home, key, &format!("{command} with the variable"));
        }
        let call = call(command, &home, Some(invalid));
        assert_eq!(call.error()["code"], "INVALID_KEY");
        check_not_printed(
            &call,
            &home,
            invalid,
            &format!("{command} with an invalid variable"),
        );
    }

    // Commands that do not use the key, run with the variable set to a
    // valid and to an invalid key, with and without 0x.
    let other_commands: [&[&str]; 8] = [
        &["version"],
        &["--version"],
        &["schema"],
        &["help"],
        &["help", "init"],
        &["init", "--help"],
        &["address", "--help"],
        &["help", "address"],
    ];
    for args in other_commands {
        for (value, digits) in [
            (key.to_owned(), key),
            (format!("0x{key}"), key),
            (invalid.to_owned(), invalid),
            (format!("0x{invalid}"), invalid),
        ] {
            let mut process = Command::new(BINARY);
            process.args(args).env(KEY_ENV, &value);
            let call = run_command(&mut process);
            assert!(call.is_ok(), "{args:?}");
            check_not_printed(&call, &home, digits, &format!("{args:?} with the variable"));
        }
    }

    // An invalid key file whose text is almost a key.
    let broken = scratch.home("broken");
    fs::create_dir_all(&broken).unwrap();
    set_mode(&broken, 0o700);
    fs::write(broken.join("key"), format!("0x{invalid}g\n")).unwrap();
    set_mode(&broken.join("key"), 0o600);
    for command in ["init", "address"] {
        let call = call(command, &broken, None);
        assert_eq!(call.error()["code"], "INVALID_KEY");
        check_not_printed(
            &call,
            &broken,
            invalid,
            &format!("{command} with an invalid file"),
        );
    }

    // A key passed by mistake as an argument is refused and not repeated.
    let arguments: [Vec<String>; 6] = [
        vec!["init".into(), key.into()],
        vec!["init".into(), format!("0x{key}")],
        vec!["address".into(), "--key".into(), key.into()],
        vec!["init".into(), format!("--key=0x{key}")],
        vec![key.into()],
        vec!["help".into(), key.into()],
    ];
    for args in &arguments {
        let mut process = Command::new(BINARY);
        process.args(args).env_remove(KEY_ENV);
        let call = run_command(&mut process);
        assert_eq!(call.error()["code"], "USAGE", "{args:?}");
        check_not_printed(&call, &home, key, &format!("argument {args:?}"));
    }
}

#[test]
fn existing_directory_keeps_its_mode_and_exposed_key_is_reported() {
    let scratch = Scratch::new("exposed");

    let open_home = scratch.home("open");
    fs::create_dir_all(&open_home).unwrap();
    set_mode(&open_home, 0o755);
    for command in ["init", "address"] {
        let call = call(command, &open_home, None);
        assert!(call.is_ok(), "{command}");
        assert_eq!(warning_codes(&call), ["INSECURE_PERMISSIONS"], "{command}");
    }
    assert_eq!(mode(&open_home), 0o755);
    assert_eq!(mode(&open_home.join("key")), 0o600);

    let home = scratch.home("private");
    call("init", &home, None);
    assert!(warning_codes(&call("address", &home, None)).is_empty());
    set_mode(&home.join("key"), 0o644);
    for command in ["init", "address"] {
        let call = call(command, &home, None);
        assert!(call.is_ok(), "{command}");
        assert_eq!(warning_codes(&call), ["INSECURE_PERMISSIONS"], "{command}");
    }
    assert_eq!(mode(&home.join("key")), 0o644);
    assert_eq!(mode(&home), 0o700);
}

#[test]
fn permission_warnings_give_a_shell_command_that_works_for_any_path() {
    let scratch = Scratch::new("quoted");
    // A neighbor that an unquoted path with a space would also name.
    let neighbor = scratch.home("my");
    fs::create_dir_all(&neighbor).unwrap();
    set_mode(&neighbor, 0o755);

    for name in ["my wallet", "it's my wallet"] {
        let home = scratch.home(name);
        call("init", &home, None);
        set_mode(&home, 0o755);
        set_mode(&home.join("key"), 0o644);

        let exposed = call("address", &home, None);
        assert_eq!(
            warning_codes(&exposed),
            ["INSECURE_PERMISSIONS", "INSECURE_PERMISSIONS"]
        );
        let quoted = |path: &Path| format!("'{}'", path.to_str().unwrap().replace('\'', r"'\''"));
        let messages: Vec<&str> = exposed.envelope["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|warning| warning["message"].as_str().unwrap())
            .collect();
        assert!(
            messages[0].ends_with(&format!("; run: chmod 700 {}", quoted(&home))),
            "{}",
            messages[0]
        );
        assert!(
            messages[1].ends_with(&format!("; run: chmod 600 {}", quoted(&home.join("key")))),
            "{}",
            messages[1]
        );

        // The suggested commands, run by a shell, fix exactly these paths.
        for message in messages {
            let (_, command) = message.split_once("; run: ").unwrap();
            let status = Command::new("sh")
                .args(["-c", command])
                .stdin(Stdio::null())
                .status()
                .unwrap();
            assert!(status.success(), "{command}");
        }
        assert_eq!(mode(&home), 0o700, "{name}");
        assert_eq!(mode(&home.join("key")), 0o600, "{name}");
        assert!(warning_codes(&call("address", &home, None)).is_empty());
    }
    assert_eq!(mode(&neighbor), 0o755);
}

#[test]
fn missing_wallet_and_unusable_paths_are_reported_with_their_codes() {
    let scratch = Scratch::new("errors");

    for command in ["address", "balance"] {
        let none = call(command, &scratch.home("none"), None);
        assert_eq!(none.error()["code"], "NO_WALLET", "{command}");
        assert_eq!(none.error()["hint"], "run: x402-wallet init", "{command}");
        // Asking for a missing wallet creates nothing.
        assert!(!scratch.home("none").exists(), "{command}");
    }
    let empty = scratch.home("empty");
    fs::create_dir_all(&empty).unwrap();
    set_mode(&empty, 0o700);
    assert_eq!(call("address", &empty, None).error()["code"], "NO_WALLET");
    assert!(entries(&empty).is_empty());
    assert_eq!(mode(&empty), 0o700);

    let file = scratch.home("file");
    fs::write(&file, "").unwrap();
    for command in ["init", "address"] {
        assert_eq!(
            call(command, &file, None).error()["code"],
            "IO_ERROR",
            "{command}"
        );
    }
    let missing_parent = scratch.home("missing").join("wallet");
    let call_without_parent = call("init", &missing_parent, None);
    assert_eq!(call_without_parent.error()["code"], "IO_ERROR");
    assert_eq!(
        call_without_parent.error()["hint"],
        "create the parent directory first; only the last directory of the path is created"
    );
    assert!(!scratch.home("missing").exists());

    let key_is_a_directory = scratch.home("key-dir");
    fs::create_dir_all(key_is_a_directory.join("key")).unwrap();
    for command in ["init", "address"] {
        let call = call(command, &key_is_a_directory, None);
        assert_eq!(call.error()["code"], "IO_ERROR", "{command}");
    }
}

#[test]
fn data_directory_comes_from_home_flag_or_home_variable() {
    let scratch = Scratch::new("home");

    // Without --home: $HOME/.x402-wallet.
    let mut process = Command::new(BINARY);
    process
        .arg("init")
        .env_remove(KEY_ENV)
        .env("HOME", &scratch.0);
    let call = run_command(&mut process);
    let expected = scratch.0.join(".x402-wallet");
    assert_eq!(call.data()["home"], expected.to_str().unwrap());
    assert!(expected.join("key").is_file());

    // --home before the command, and a relative path made absolute.
    let mut process = Command::new(BINARY);
    process
        .args(["--home", "relative", "init"])
        .env_remove(KEY_ENV)
        .current_dir(&scratch.0);
    let call = run_command(&mut process);
    let expected = scratch.0.join("relative");
    assert_eq!(call.data()["home"], expected.to_str().unwrap());
    assert!(expected.join("key").is_file());

    // Neither --home nor HOME, and an empty --home.
    for (args, home) in [
        (vec!["address"], None),
        (vec!["address", "--home", ""], Some("/")),
    ] {
        let mut process = Command::new(BINARY);
        process.args(&args).env_remove(KEY_ENV).env_remove("HOME");
        if let Some(home) = home {
            process.env("HOME", home);
        }
        assert_eq!(
            run_command(&mut process).error()["code"],
            "USAGE",
            "{args:?}"
        );
    }
}

#[test]
fn address_makes_no_network_request() {
    let scratch = Scratch::new("offline");
    let home = scratch.home("wallet");
    let created = call("init", &home, None);
    // Every proxy variable points to a local listener that counts the
    // connections reaching it.
    let listener = TcpListener::bind("127.0.0.1:0").expect("a local port is free");
    listener.set_nonblocking(true).unwrap();
    let proxy = format!("http://{}/", listener.local_addr().unwrap());
    let connections = || {
        let mut count = 0;
        while listener.accept().is_ok() {
            count += 1;
        }
        count
    };
    for subcommand in ["address", "init"] {
        let mut process = command([subcommand, "--home"]);
        process.arg(&home);
        for name in PROXY_VARIABLES {
            process.env(name, &proxy);
        }
        let shown = run_command(&mut process);
        assert_eq!(
            shown.data()["address"],
            created.data()["address"],
            "{subcommand}"
        );
        assert_eq!(connections(), 0, "{subcommand}");
    }
    // Control: a command that does read the network connects to the proxy.
    let mut process = command(["balance", "--network", "base"]);
    process.args(["--rpc", "http://rpc.invalid/", "--timeout", "5"]);
    process.arg("--home").arg(&home);
    for name in PROXY_VARIABLES {
        process.env(name, &proxy);
    }
    let child = process
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the binary starts");
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut reached = 0;
    while reached == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
        // Each accepted connection is closed at once, which ends the request.
        reached = connections();
    }
    let read = check_output(child.wait_with_output().expect("the binary ends"));
    assert_eq!(reached, 1);
    assert_eq!(read.error()["code"], "RPC_UNAVAILABLE");
}
