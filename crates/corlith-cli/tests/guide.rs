//! Every `corlith` command the guide and the README show names commands and options the program
//! has. Nothing is run here: what a command does is held by the tests of its own.

use clap::{Command, CommandFactory};
use corlith_cli::Cli;

/// The commands `text` shows: the lines of its code blocks that begin with `corlith`, and the
/// spans of code in its running text that do.
fn commands(text: &str) -> Vec<String> {
    let (mut blocks, mut prose, mut inside, mut held) =
        (Vec::new(), String::new(), false, String::new());
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("```") {
            inside = !inside;
        } else if inside {
            held.push_str(line.trim_start_matches("$ "));
            if held.ends_with('\\') {
                held.pop();
                continue;
            }
            blocks.push(std::mem::take(&mut held));
        } else {
            prose.push_str(line);
            prose.push(' ');
        }
    }
    blocks.extend(prose.split('`').skip(1).step_by(2).map(str::to_owned));
    blocks
        .into_iter()
        .filter(|command| command.starts_with("corlith "))
        .collect()
}

/// What `command` names that the program does not have, if anything.
fn unknown(root: &Command, command: &str) -> Option<String> {
    let mut at = root;
    let mut words = command
        .split_whitespace()
        .skip(1)
        .take_while(|word| !matches!(*word, "|" | ">" | ">>" | "<" | "&&" | ";" | "#" | "--"));
    let mut positional = false;
    while let Some(word) = words.next() {
        let word = word.trim_matches(|c| matches!(c, '[' | ']'));
        if word.is_empty() || word.starts_with('@') || word.starts_with(['…', '.']) {
            continue;
        }
        // Read before the command line is parsed (`remote.rs`), so clap has no such option.
        if word == "--target" {
            words.next();
            continue;
        }
        if let Some(long) = word.strip_prefix("--") {
            let (long, value) = long
                .split_once('=')
                .map_or((long, false), |(l, _)| (l, true));
            let Some(option) = at
                .get_arguments()
                .chain(root.get_arguments())
                .find(|arg| arg.get_long() == Some(long))
            else {
                if matches!(long, "help" | "version") {
                    continue;
                }
                return Some(format!("--{long}"));
            };
            if !value && option.get_action().takes_values() {
                words.next();
            }
        } else if word.starts_with('-') {
            continue;
        } else if !positional && let Some(sub) = at.find_subcommand(word) {
            at = sub;
            // What follows `preview run <name>` is a command of its own.
            if at.get_name() == "run" && command.starts_with("corlith preview run ") {
                let rest: Vec<&str> = words.skip(1).collect();
                return unknown(root, &format!("corlith {}", rest.join(" ")));
            }
        } else if at.has_subcommands()
            && !positional
            && word.chars().all(|c| c.is_ascii_lowercase() || c == '-')
            && word != "help"
        {
            return Some(word.to_owned());
        } else {
            positional = true;
        }
    }
    None
}

#[test]
fn every_command_the_guide_shows_exists() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let mut files = vec![std::path::PathBuf::from(format!("{root}/README.md"))];
    files.extend(
        std::fs::read_dir(format!("{root}/docs/guide"))
            .expect("the guide")
            .map(|entry| entry.expect("an entry").path()),
    );
    let mut program = Cli::command();
    program.build();
    let (mut read, mut wrong) = (0, Vec::new());
    for file in files {
        let text = std::fs::read_to_string(&file).expect("a page");
        for command in commands(&text) {
            read += 1;
            if let Some(word) = unknown(&program, &command) {
                wrong.push(format!("{}: `{command}`: {word}", file.display()));
            }
        }
    }
    assert!(read > 200, "the commands were found: {read}");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // The check does refuse.
    for command in ["corlith user destroy", "corlith migrate --sideways"] {
        assert!(unknown(&program, command).is_some(), "{command}");
    }
}
