//! The completion of target names, added to the scripts `clap_complete` writes. Those know the
//! commands; the names are asked of `corlith targets --completion`, which only reads the file
//! beside the settings.

use clap_complete::Shell;

/// `@` parts words in bash, unless somebody took it out of `COMP_WORDBREAKS`.
const BASH: &str = r#"
_corlith_with_targets() {
    local names cur="${COMP_WORDS[COMP_CWORD]}" prev=""
    (( COMP_CWORD > 0 )) && prev="${COMP_WORDS[COMP_CWORD-1]}"
    if [[ "$cur" == @* || "$prev" == @ ]]; then
        names="$(corlith targets --completion 2>/dev/null)"
        if [[ "$cur" != @?* && "$COMP_WORDBREAKS" == *@* ]]; then
            names="${names//@/}"
            cur="${cur#@}"
        fi
        COMPREPLY=($(compgen -W "$names" -- "$cur"))
        return 0
    fi
    local skip=0
    if [[ "${COMP_WORDS[1]}" == @ ]]; then
        skip=2
    elif [[ "${COMP_WORDS[1]}" == @* ]]; then
        skip=1
    fi
    if (( skip > 0 && COMP_CWORD > skip )); then
        COMP_WORDS=("${COMP_WORDS[0]}" "${COMP_WORDS[@]:skip+1}")
        (( COMP_CWORD -= skip ))
        (( COMP_CWORD > 1 )) && prev="${COMP_WORDS[COMP_CWORD-1]}" || prev="${COMP_WORDS[0]}"
    fi
    _corlith "${COMP_WORDS[0]}" "$cur" "$prev"
}
complete -F _corlith_with_targets -o bashdefault -o default corlith
"#;

const ZSH_START: &str = "\n_corlith() {\n";
const ZSH: &str = r#"    if [[ "${words[CURRENT]}" == @* ]]; then
        compadd -- ${(f)"$(corlith targets --completion 2>/dev/null)"}
        return
    fi
    if (( CURRENT > 2 )) && [[ "${words[2]}" == @* ]]; then
        words[2]=()
        (( CURRENT-- ))
    fi
"#;

const FISH: &str = r#"
complete -c corlith -n 'string match -q "@*" -- (commandline -ct)' -f -a '(corlith targets --completion 2>/dev/null)'
"#;

/// PowerShell has a meaning of its own for `@name`, so there the names come without it.
const POWERSHELL_START: &str = "param($wordToComplete, $commandAst, $cursorPosition)\n";
const POWERSHELL: &str = r#"
    $before = @($commandAst.CommandElements | Where-Object { $_.Extent.EndOffset -lt $cursorPosition } | ForEach-Object { $_.Extent.Text })
    if ($before.Count -gt 0 -and ($before[-1] -eq '--target' -or $before -contains 'sync') -and -not $wordToComplete.StartsWith('-')) {
        corlith targets --completion 2>$null | ForEach-Object { $_.TrimStart('@') } | Where-Object { $_ -like "$wordToComplete*" } | ForEach-Object {
            [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_)
        }
        return
    }
"#;

/// `script`, which completes commands in `shell`, completing the names of targets too.
pub fn with_targets(shell: Shell, script: String) -> String {
    let after = |start: &str, more: &str| match script.find(start) {
        Some(at) => {
            let (head, tail) = script.split_at(at + start.len());
            format!("{head}{more}{tail}")
        }
        None => script.clone(),
    };
    match shell {
        Shell::Bash => script + BASH,
        Shell::Zsh => after(ZSH_START, ZSH),
        Shell::Fish => script + FISH,
        Shell::PowerShell => after(POWERSHELL_START, POWERSHELL),
        _ => script,
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory as _;

    use super::*;

    /// What the additions hang on is still in the scripts as they are generated.
    #[test]
    fn each_script_completes_targets() {
        for shell in [Shell::Bash, Shell::Zsh, Shell::Fish, Shell::PowerShell] {
            let mut script = Vec::new();
            clap_complete::generate(shell, &mut crate::Cli::command(), "corlith", &mut script);
            let script = String::from_utf8(script).expect("text");
            if shell == Shell::Bash {
                assert!(script.contains("\n_corlith() {") || script.starts_with("_corlith() {"));
            }
            let whole = with_targets(shell, script);
            assert!(whole.contains("targets --completion"), "{shell}");
        }
    }
}
