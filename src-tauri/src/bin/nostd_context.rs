//! `nostd-context`: read-only CLI and stdio MCP server over the desktop
//! app's context index (SC-15). See `docs/context/cli.md`.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let stdout = std::io::stdout();
    let stderr = std::io::stderr();
    let code = nostd_desktop_lib::context::cli::main_with_args(
        &args,
        &mut stdout.lock(),
        &mut stderr.lock(),
    );
    std::process::exit(code);
}
