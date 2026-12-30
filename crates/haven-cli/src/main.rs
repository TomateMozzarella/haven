use anyhow::Result;
use clap::{Parser, Subcommand};
use haven_core::model::{ConflictStrategy, RestoreRequest};
use haven_ipc::{send_request, IpcRequest};

#[derive(Parser)]
#[command(
    name = "haven",
    version,
    about = "Haven — Fast, reliable, resource-friendly encrypted backup CLI"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Show daemon status, uptime, and memory usage
    Status,
    /// List configured backup jobs
    Jobs,
    /// Trigger an immediate backup for a job ID
    Run { job_id: String },
    /// Preview what a backup would upload or skip without writing anything
    DryRun { job_id: String },
    /// Sync snapshot metadata from remote/local storage into the local cache
    SyncSnapshots { job_id: String },
    /// Pause an active backup
    Pause { job_id: String },
    /// Resume a paused backup
    Resume { job_id: String },
    /// Cancel a running backup
    Cancel { job_id: String },
    /// List snapshots (optionally filtered by job ID)
    Snapshots { job_id: Option<String> },
    /// Restore a snapshot to a target folder or original source location
    Restore {
        job_id: String,
        snapshot_id: String,
        #[arg(default_value = "")]
        destination: String,
        #[arg(long)]
        original: bool,
    },
    /// Verify repository integrity (optionally pass --sample 1..=100 for random sampling)
    Verify {
        job_id: String,
        #[arg(long)]
        sample: Option<u8>,
    },
    /// Prune old snapshots according to GFS retention policy
    Prune { job_id: String },
    /// Send a test notification (desktop | webhook | ntfy | smtp)
    TestNotify { channel: String },
    /// Show aggregated backup statistics
    Stats,
    /// Check GitHub Releases for a newer Haven version
    CheckUpdates,
    /// Gracefully stop the background daemon
    StopDaemon,
    /// List physical disks & partitions (works offline without daemon)
    Disks,
    /// Create a sparse deduplicated bare-metal disk or partition image (offline-capable)
    Image {
        source_device: String,
        destination_dir: String,
        #[arg(long, default_value = "")]
        passphrase: String,
        #[arg(long, default_value_t = 3)]
        compression: i32,
        #[arg(long, default_value_t = true)]
        skip_zero_blocks: bool,
    },
    /// Restore a bare-metal disk image to a target device or file (offline-capable)
    RestoreImage {
        repository_dir: String,
        image_id: String,
        target_device: String,
        #[arg(long, default_value = "")]
        passphrase: String,
        #[arg(long, default_value = "")]
        confirm_serial: String,
    },
    /// Clone a disk or partition directly to another target (offline-capable)
    Clone {
        source_device: String,
        target_device: String,
        #[arg(long, default_value = "")]
        confirm_serial: String,
        #[arg(long, default_value_t = true)]
        verify: bool,
    },
    /// Build a bootable Rescue USB kit / WinPE / Linux ISO bundle (offline-capable)
    Rescue {
        output_dir: String,
        #[arg(long, default_value = "usb_kit")]
        mode: String,
    },
}

fn resolve_cli_passphrase(flag_value: String) -> String {
    if !flag_value.is_empty() {
        flag_value
    } else {
        std::env::var("HAVEN_PASSPHRASE").unwrap_or_default()
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    // Offline-capable bare-metal commands run directly via haven-core (for WinPE / Linux Live USB)
    match cli.command {
        Commands::Disks => {
            let inv = haven_core::disks::get_disk_inventory()?;
            println!("{}", serde_json::to_string_pretty(&inv)?);
            return Ok(());
        }
        Commands::Image {
            source_device,
            destination_dir,
            passphrase,
            compression,
            skip_zero_blocks,
        } => {
            let rep = haven_core::disks::create_disk_image(&haven_core::model::DiskImageRequest {
                source_device,
                destination_dir,
                passphrase: resolve_cli_passphrase(passphrase),
                compression_level: compression,
                skip_zero_blocks,
                use_vss: true,
            })?;
            println!("{}", serde_json::to_string_pretty(&rep)?);
            return Ok(());
        }
        Commands::RestoreImage {
            repository_dir,
            image_id,
            target_device,
            passphrase,
            confirm_serial,
        } => {
            let rep =
                haven_core::disks::restore_disk_image(&haven_core::model::DiskImageRestoreRequest {
                    repository_dir,
                    image_id,
                    target_device,
                    passphrase: resolve_cli_passphrase(passphrase),
                    confirm_target_serial: confirm_serial,
                })?;
            println!("{}", serde_json::to_string_pretty(&rep)?);
            return Ok(());
        }
        Commands::Clone {
            source_device,
            target_device,
            confirm_serial,
            verify,
        } => {
            let rep = haven_core::disks::clone_disk(&haven_core::model::DiskCloneRequest {
                source_device,
                target_device,
                confirm_target_serial: confirm_serial,
                verify_after_clone: verify,
                skip_zero_blocks: true,
            })?;
            println!("{}", serde_json::to_string_pretty(&rep)?);
            return Ok(());
        }
        Commands::Rescue { output_dir, mode } => {
            let rep = haven_core::disks::build_rescue_media(
                &haven_core::model::RescueMediaRequest {
                    output_dir,
                    mode,
                    include_current_config: false,
                },
                None,
            )?;
            println!("{}", serde_json::to_string_pretty(&rep)?);
            return Ok(());
        }
        other => {
            let req = match other {
                Commands::Status => IpcRequest::DaemonStatus,
                Commands::Jobs => IpcRequest::ListJobs,
                Commands::Run { job_id } => IpcRequest::RunBackup { job_id },
                Commands::DryRun { job_id } => IpcRequest::DryRunBackup { job_id },
                Commands::SyncSnapshots { job_id } => IpcRequest::SyncRepoSnapshots { job_id },
                Commands::Pause { job_id } => IpcRequest::PauseJob { job_id },
                Commands::Resume { job_id } => IpcRequest::ResumeJob { job_id },
                Commands::Cancel { job_id } => IpcRequest::CancelJob { job_id },
                Commands::Snapshots { job_id } => IpcRequest::ListSnapshots { job_id },
                Commands::Restore {
                    job_id,
                    snapshot_id,
                    destination,
                    original,
                } => IpcRequest::Restore(RestoreRequest {
                    job_id,
                    snapshot_id,
                    paths: vec![],
                    destination,
                    conflict: ConflictStrategy::Rename,
                    restore_to_original: original,
                }),
                Commands::Verify { job_id, sample } => IpcRequest::VerifyJob {
                    job_id,
                    sample_percent: sample,
                },
                Commands::Prune { job_id } => IpcRequest::PruneJob { job_id },
                Commands::TestNotify { channel } => IpcRequest::TestNotification { channel },
                Commands::Stats => IpcRequest::GetStats,
                Commands::CheckUpdates => IpcRequest::CheckUpdates,
                Commands::StopDaemon => IpcRequest::Shutdown,
                Commands::Disks
                | Commands::Image { .. }
                | Commands::RestoreImage { .. }
                | Commands::Clone { .. }
                | Commands::Rescue { .. } => unreachable!(),
            };

            let resp = send_request(&req).await?;
            if resp.ok {
                if let Some(data) = resp.data {
                    println!("{}", serde_json::to_string_pretty(&data)?);
                } else {
                    println!("OK");
                }
            } else {
                eprintln!("Error: {}", resp.error.unwrap_or_else(|| "Unknown error".into()));
                std::process::exit(1);
            }
        }
    }
    Ok(())
}
