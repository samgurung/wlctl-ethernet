use clap::{Command, arg, crate_version};

pub fn cli() -> Command {
    Command::new("wlctl-ethernet")
        .about("TUI for managing wired and wireless connections using NetworkManager")
        .version(crate_version!())
        // Root-level args (--mode) are for launching the TUI; they do not apply
        // when a subcommand like `doctor` is used.
        .args_conflicts_with_subcommands(true)
        .arg(
            arg!(--mode <mode>)
                .short('m')
                .required(false)
                .help("View to open (ethernet is the default; station/ap need WiFi hardware)")
                .value_parser(["ethernet", "wired", "station", "ap"]),
        )
        .subcommand(
            Command::new("doctor")
                .about("Diagnose why the network isn't working (driver, DHCP, DNS, ...)"),
        )
}
