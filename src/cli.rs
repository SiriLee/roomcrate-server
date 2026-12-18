use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "roomcrate",
    version,
    about = "Temporary invite-code rooms for LAN text and file sharing"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Run the HTTP and admin server
    Serve(ServeArgs),
    /// Manage a running server through its local Unix socket
    Admin(AdminArgs),
}

#[derive(Debug, Args)]
pub struct ServeArgs {
    #[arg(long, env = "ROOMCRATE_CONFIG", value_name = "PATH")]
    pub config: PathBuf,
}

#[derive(Debug, Args)]
pub struct AdminArgs {
    #[arg(long, env = "ROOMCRATE_CONFIG", value_name = "PATH")]
    pub config: PathBuf,
    #[arg(long)]
    pub json: bool,
    #[command(subcommand)]
    pub command: AdminCommand,
}

#[derive(Debug, Subcommand)]
pub enum AdminCommand {
    /// Show server status and effective limits
    Status,
    /// List active rooms without credentials or content
    Rooms,
    /// Force-close a room by internal room ID
    Close { room_id: String },
    /// Remove expired rooms, orphan files and temporary files
    Cleanup,
    /// Change a numeric limit in the running server (not persisted)
    SetLimit { key: String, value: u64 },
}

impl Cli {
    pub fn config_path(&self) -> &PathBuf {
        match &self.command {
            Command::Serve(args) => &args.config,
            Command::Admin(args) => &args.config,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_serve() {
        let cli =
            Cli::try_parse_from(["roomcrate", "serve", "--config", "/tmp/c.toml"]).expect("parse");
        assert_eq!(cli.config_path(), &PathBuf::from("/tmp/c.toml"));
        assert!(matches!(cli.command, Command::Serve(_)));
    }

    #[test]
    fn parses_admin_commands() {
        let cli = Cli::try_parse_from([
            "roomcrate",
            "admin",
            "--config",
            "/tmp/c.toml",
            "--json",
            "set-limit",
            "max_rooms",
            "30",
        ])
        .expect("parse");
        match cli.command {
            Command::Admin(args) => {
                assert!(args.json);
                assert_eq!(args.config, PathBuf::from("/tmp/c.toml"));
                match args.command {
                    AdminCommand::SetLimit { key, value } => {
                        assert_eq!(key, "max_rooms");
                        assert_eq!(value, 30);
                    }
                    other => panic!("unexpected command: {other:?}"),
                }
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn rejects_missing_config() {
        // `--config` can be omitted only when ROOMCRATE_CONFIG is set.
        let result = Cli::try_parse_from(["roomcrate", "serve"]);
        assert!(result.is_err());
    }
}
