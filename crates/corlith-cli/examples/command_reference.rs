//! Print the reference of the tool commands (`docs/guide/tool-commands.md`).

fn main() {
    print!("{}", corlith_cli::reference::command_reference());
}
