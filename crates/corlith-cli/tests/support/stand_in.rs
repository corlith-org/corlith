//! Stands in for `ssh`, `docker` and `podman` in `tests/targets.rs`, which compiles it under those
//! names. It writes down its arguments and runs the command here. A server or a container is a
//! directory below `STAND_IN_ROOT`.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// The words of a line as `sh` reads them, for what `remote::quote` writes: bare words, words in
/// single quotes, and a quote after a backslash.
fn words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' => words.extend(word.take()),
            '\'' => {
                let word = word.get_or_insert_default();
                loop {
                    match chars.next().expect("a closing quote") {
                        '\'' => break,
                        c => word.push(c),
                    }
                }
            }
            '\\' => word
                .get_or_insert_default()
                .push(chars.next().expect("a character")),
            c if c.is_ascii_alphanumeric() || "_-./:,@+=&".contains(c) => {
                word.get_or_insert_default().push(c);
            }
            c => panic!("a shell would see {c:?} in {line}"),
        }
    }
    words.extend(word);
    words
}

fn main() {
    let mut args = std::env::args();
    let itself = PathBuf::from(args.next().expect("a name"));
    let mut program = itself
        .file_stem()
        .expect("a name")
        .to_string_lossy()
        .into_owned();
    let mut args: Vec<String> = args.collect();
    let var = |name: &str| std::env::var(name).ok();
    let mut log = std::fs::File::options()
        .create(true)
        .append(true)
        .open(var("STAND_IN_LOG").expect("a log"))
        .expect("opens");
    writeln!(log, "{program} {args:?}").expect("writes");

    let mut dir = PathBuf::from(var("STAND_IN_ROOT").expect("a root"));
    if program == "ssh" {
        if let Some(greeting) = var("STAND_IN_GREETING") {
            println!("{greeting}");
        }
        let line = args.pop().expect("a line");
        dir.push(args.pop().expect("a host"));
        let mut line = words(&line);
        if line[0] == "cd" {
            assert_eq!(line[2..4], ["&&", "exec"]);
            dir.push(&line[1]);
            line.drain(..4);
        } else {
            assert_eq!(line[0], "exec");
            line.drain(..1);
        }
        program = line.remove(0);
        args = line;
    }
    if program == "docker" || program == "podman" {
        assert_eq!(args.remove(0), "exec");
        while args[0].starts_with('-') {
            if args.remove(0) == "-w" {
                args.remove(0);
            }
        }
        dir.push(args.remove(0));
        program = args.remove(0);
    }
    assert_eq!(program, "corlith");

    let mut command = Command::new(var("STAND_IN_CORLITH").expect("the program"));
    command.args(&args).current_dir(dir);
    let sends = args.get(1).is_some_and(|arg| arg == "send");
    if sends && var("STAND_IN_WHOLE").is_some() {
        command.arg("--whole");
    }
    let cut: Option<u64> = var("STAND_IN_CUT")
        .filter(|_| sends)
        .map(|n| n.parse().expect("a number"));
    let status = if let Some(cut) = cut {
        // The connection breaks after so many bytes.
        let mut child = command.stdout(Stdio::piped()).spawn().expect("starts");
        let mut from = child.stdout.take().expect("output").take(cut);
        let _ = std::io::copy(&mut from, &mut std::io::stdout());
        let _ = child.kill();
        let _ = child.wait();
        std::process::exit(255);
    } else {
        command.status().expect("starts")
    };
    if sends && var("STAND_IN_ENDS_BADLY").is_some() {
        std::process::exit(255);
    }
    std::process::exit(status.code().unwrap_or(1));
}
