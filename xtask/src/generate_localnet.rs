use std::{net::SocketAddr, path::PathBuf};

use alloy_primitives::Address;
use eyre::{OptionExt as _, WrapErr as _, ensure};
use rand_08::SeedableRng as _;
use reth_network_peers::pk2id;
use secp256k1::SECP256K1;
use serde::Serialize;

use crate::genesis_args::GenesisArgs;

/// Generates a config file to run a bunch of validators locally.
///
/// This includes generating a genesis.
#[derive(Debug, clap::Parser)]
pub(crate) struct GenerateLocalnet {
    /// The target directory that will be populated with the
    ///
    /// If this directory exists but is not empty the operation will fail unless `--force`
    /// is specified. In this case the target directory will be first cleaned.
    #[arg(long, short, value_name = "DIR")]
    output: PathBuf,

    /// Whether to overwrite `output`.
    #[arg(long)]
    force: bool,

    #[clap(flatten)]
    genesis_args: GenesisArgs,
}

impl GenerateLocalnet {
    pub(crate) async fn run(self) -> eyre::Result<()> {
        let Self {
            output,
            force,
            genesis_args,
        } = self;

        // Copy the seed here before genesis_args are consumed.
        let seed = genesis_args.seed;
        let zone_count = genesis_args.zone_count;

        let (genesis, consensus_config, validator_addresses) = genesis_args
            .generate_genesis()
            .await
            .wrap_err("failed to generate genesis")?;

        let consensus_config = consensus_config
            .ok_or_eyre("no consensus config generated; did you provide --validators?")?;

        std::fs::create_dir_all(&output).wrap_err_with(|| {
            format!("failed creating target directory at `{}`", output.display())
        })?;

        if force {
            eprintln!(
                "--force was specified: deleting all files in target directory `{}`",
                output.display()
            );
            // XXX: this first removes the directory and then recreates it. Small workaround
            // so that one doesn't have to iterate through the entire thing recursively.
            std::fs::remove_dir_all(&output)
                .and_then(|_| std::fs::create_dir(&output))
                .wrap_err_with(|| {
                    format!("failed clearing target directory at `{}`", output.display())
                })?;
        } else {
            let target_is_empty = std::fs::read_dir(&output)
                .wrap_err_with(|| {
                    format!(
                        "failed reading target directory `{}` to determine if it is empty",
                        output.display()
                    )
                })?
                .next()
                .is_none();
            ensure!(
                target_is_empty,
                "target directory `{}` is not empty; delete all its contents or rerun command with --force",
                output.display(),
            );
        }

        let mut rng =
            rand_08::rngs::StdRng::seed_from_u64(seed.unwrap_or_else(rand_08::random::<u64>));
        let mut trusted_peers = vec![];

        let mut start_script = String::from("#!/bin/bash\n\n# Start localnet nodes\n\n");

        let mut all_configs = vec![];
        for (i, validator) in consensus_config.validators.iter().enumerate() {
            let validator_address = validator_addresses[i];
            let (execution_p2p_signing_key, execution_p2p_identity) = {
                let (sk, pk) = SECP256K1.generate_keypair(&mut rng);
                (sk, pk2id(&pk))
            };

            let consensus_p2p_port = validator.addr.port();
            let execution_p2p_port = consensus_p2p_port + 1;

            trusted_peers.push(format!(
                "enode://{execution_p2p_identity:x}@{}",
                SocketAddr::new(validator.addr.ip(), execution_p2p_port),
            ));

            all_configs.push((
                validator.clone(),
                ConfigOutput {
                    consensus_on_disk_signing_key: validator.signing_key.to_string(),
                    consensus_on_disk_signing_share: validator
                        .signing_share
                        .as_ref()
                        .map(|s| s.to_string()),

                    consensus_p2p_port,
                    execution_p2p_port,

                    execution_p2p_disc_key: execution_p2p_signing_key.display_secret().to_string(),
                    execution_p2p_identity: format!("{execution_p2p_identity:x}"),
                },
                validator_address,
            ));
        }

        let genesis_ser = serde_json::to_string_pretty(&genesis)
            .wrap_err("failed serializing genesis as json")?;
        let genesis_dst = output.join("genesis.json");
        std::fs::write(&genesis_dst, &genesis_ser)
            .wrap_err_with(|| format!("failed writing genesis to `{}`", genesis_dst.display()))?;

        for (validator, config, validator_address) in all_configs.into_iter() {
            let target_dir = validator.dst_dir(&output);
            std::fs::create_dir(&target_dir).wrap_err_with(|| {
                format!(
                    "failed creating target directory to store validator specifici keys at `{}`",
                    &target_dir.display()
                )
            })?;

            let signing_key_dst = validator.dst_signing_key(&output);
            std::fs::write(&signing_key_dst, config.consensus_on_disk_signing_key).wrap_err_with(
                || {
                    format!(
                        "failed writing signing key to `{}`",
                        signing_key_dst.display()
                    )
                },
            )?;
            let signing_share_dst = validator.dst_signing_share(&output);
            if let Some(share_content) = config.consensus_on_disk_signing_share {
                std::fs::write(&signing_share_dst, share_content).wrap_err_with(|| {
                    format!(
                        "failed writing signing share to `{}`",
                        signing_share_dst.display()
                    )
                })?;
            }

            let enode_key_dst = validator.dst_dir(&output).join("enode.key");
            std::fs::write(&enode_key_dst, config.execution_p2p_disc_key).wrap_err_with(|| {
                format!("failed writing enode key to `{}`", enode_key_dst.display())
            })?;
            let enode_identity_dst = validator.dst_dir(&output).join("enode.identity");
            std::fs::write(&enode_identity_dst, &config.execution_p2p_identity).wrap_err_with(
                || {
                    format!(
                        "failed writing enode identity to `{}`",
                        enode_identity_dst.display()
                    )
                },
            )?;

            println!("run the node with the following command:\n");
            let mut cmd = format!(
                "cargo run --bin tempo -- node \
                \\\n--consensus.signing-key {signing_key} \
                \\\n--consensus.listen-address 127.0.0.1:{listen_port} \
                \\\n--consensus.metrics-address 127.0.0.1:{metrics_port} \
                \\\n--chain {genesis} \
                \\\n--datadir {datadir} \
                \\\n--trusted-peers {trusted_peers} \
                \\\n--port {execution_p2p_port} \
                \\\n--discovery.port {execution_p2p_port} \
                \\\n--p2p-secret-key {execution_p2p_secret_key} \
                \\\n--authrpc.port {authrpc_port} \
                \\\n--http \
                \\\n--http.port {http_port} \
                \\\n--ws \
                \\\n--ws.port {ws_port} \
                \\\n--http.api eth,net,web3,txpool,trace,admin \
                \\\n--color never \
                \\\n--consensus.zone-count {zone_count} \
                \\\n-vvvv \
                \\\n--consensus.bypass-ip-check \
                \\\n--consensus.allow-private-ips \
                \\\n--consensus.fee-recipient {fee_recipient}",
                signing_key = signing_key_dst.display(),
                listen_port = config.consensus_p2p_port,
                metrics_port = config.consensus_p2p_port + 2,
                genesis = genesis_dst.display(),
                datadir = target_dir.display(),
                trusted_peers = trusted_peers.join(","),
                execution_p2p_port = config.execution_p2p_port,
                execution_p2p_secret_key = enode_key_dst.display(),
                fee_recipient = validator_address,
                authrpc_port = config.execution_p2p_port + 2,
                http_port = config.consensus_p2p_port + 4,
                ws_port = config.consensus_p2p_port + 5,
            );

            if validator.signing_share.is_some() {
                cmd.push_str(&format!(" \\\n--consensus.signing-share {}", signing_share_dst.display()));
            }

            cmd.push_str(&format!(" >./orqus-sx-{}.log 2>&1 &", config.execution_p2p_port));

            

            println!("{cmd}\n\n");
            start_script.push_str(&cmd);
            start_script.push_str("\n\n");
        }

        let start_script_path = output.join("start.sh");
        std::fs::write(&start_script_path, &start_script)
            .wrap_err_with(|| format!("failed writing start script to `{}`", start_script_path.display()))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(file) = std::fs::File::open(&start_script_path) {
                if let Ok(metadata) = file.metadata() {
                    let mut perms = metadata.permissions();
                    perms.set_mode(0o755);
                    let _ = std::fs::set_permissions(&start_script_path, perms);
                }
            }
        }

        println!("Localnet start script generated at: {}", start_script_path.display());

        Ok(())
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct ConfigOutput {
    consensus_on_disk_signing_key: String,
    consensus_on_disk_signing_share: Option<String>,
    consensus_p2p_port: u16,
    execution_p2p_port: u16,
    execution_p2p_disc_key: String,
    execution_p2p_identity: String,
}
