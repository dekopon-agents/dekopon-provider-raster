//! The built component under the limits it is meant to run with.
use dekopon_broker_host::{
    BrokerHostError, BrokerHostLimits, BrokerHostOptions, BrokerProviderRegistry,
    asset::AssetInputs,
};
use dekopon_broker_protocol::{AssetEncoding, AssetRow, DerivedAsset, Streams};
use dekopon_capability::{
    AssetConstraints, AuthorizedInvocation, ExecutionConstraints, ProposedInvocation,
    broker::AuthorizationGate,
};
use dekopon_core::{Actor, TraceId};
use dekopon_provider_sdk::{CommandRunOutcome, provider};
use dekopon_raster_provider::RasterProvider;
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::OnceLock,
    time::Duration,
};

pub const FUEL: u64 = 100_000_000_000;
pub const MEMORY: usize = 512 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(120);

pub fn component() -> PathBuf {
    std::env::var_os("DEKOPON_PROVIDER_COMPONENT")
        .expect("DEKOPON_PROVIDER_COMPONENT must point at a freshly built component")
        .into()
}

struct Broker {
    runtime: tokio::runtime::Runtime,
    registry: BrokerProviderRegistry,
    _files: tempfile::TempDir,
}

/// One for all tests: compiling the component is the slow part.
fn broker() -> &'static Broker {
    static BROKER: OnceLock<Broker> = OnceLock::new();
    BROKER.get_or_init(|| {
        let limits = BrokerHostLimits {
            fuel: FUEL,
            max_memory_bytes: MEMORY,
            max_timeout: TIMEOUT,
            ..Default::default()
        };
        let options = BrokerHostOptions {
            max_total_memory_bytes: None,
            ..Default::default()
        };
        let files = tempfile::tempdir().expect("a directory");
        let runtime = tokio::runtime::Runtime::new().expect("a runtime");
        let mut registry = runtime
            .block_on(BrokerProviderRegistry::load_with_options(
                [component()],
                limits,
                None,
                &options,
            ))
            .expect("the component loads");
        registry.set_assets(dekopon_http_host::asset::AssetDirectory::new(
            files.path().into(),
            256 * 1024 * 1024,
        ));
        Broker {
            runtime,
            registry,
            _files: files,
        }
    })
}

/// What an agent and the gateway get back from one command.
#[derive(Debug)]
pub struct Answer {
    /// The line it prints, or the refusal.
    pub text: String,
    /// What a command that worked says beside its answer.
    pub aside: String,
    pub failed: bool,
    pub files: Vec<(String, Vec<u8>)>,
    pub derived: Option<DerivedAsset>,
    pub fuel: u64,
    pub memory: u64,
}

/// Runs a `raster` command line; `files` are `chat-asset:1` onwards.
pub fn run(line: &str, files: &[&[u8]]) -> Answer {
    replay(line, files, None)
}

/// The same, when the gateway still has `earlier` results of the first file.
pub fn replay(line: &str, files: &[&[u8]], earlier: Option<Vec<DerivedAsset>>) -> Answer {
    let words: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
    let CommandRunOutcome::Proposed {
        capability, input, ..
    } = provider::command::<RasterProvider>(&words, false)
    else {
        panic!("{line} proposes nothing")
    };
    let authorized = authorize(capability.as_str(), input);
    let mut rows = Vec::new();
    let mut descriptors = Vec::new();
    let mut originals = Vec::new();
    for (id, bytes) in (1..).zip(files) {
        let mut file = tempfile::NamedTempFile::new().expect("a file");
        file.write_all(bytes).expect("room for it");
        descriptors.push(std::fs::File::open(file.path()).expect("the file").into());
        originals.push(file);
        rows.push(AssetRow {
            id,
            content_type: "application/octet-stream".into(),
            encoding: AssetEncoding::Identity,
            bytes: Some(bytes.len() as u64),
            origin: "chat".into(),
            sent: false,
            derived: earlier.clone(),
        });
    }
    let (writer, mut reader) = UnixStream::pair().expect("a socket");
    let inputs = AssetInputs {
        rows,
        descriptors,
        streams: Some(Streams {
            stdin: None,
            stdout: writer.into(),
        }),
        ..Default::default()
    };
    let broker = broker();
    let result = broker
        .runtime
        .block_on(broker.registry.invoke(authorized, None, inputs));
    for (file, bytes) in originals.iter().zip(files) {
        let after = std::fs::read(file.path()).expect("the original");
        assert!(after == *bytes, "{line} changed an original");
    }
    let mut text = String::new();
    reader.read_to_string(&mut text).expect("text");
    match result {
        Ok(output) => {
            let usage = output.usage.expect("usage");
            let attached = &output.assets.attached;
            assert!(output.assets.sent.is_empty() && output.assets.removed.is_empty());
            let files = attached.iter().map(|made| {
                let file = output.assets.files[made.descriptor as usize].file();
                (made.content_type.clone(), contents(file))
            });
            Answer {
                text,
                aside: output.stderr,
                failed: false,
                files: files.collect(),
                derived: attached
                    .first()
                    .and_then(|made| made.derivation.clone())
                    .map(|derivation| DerivedAsset { id: 9, derivation }),
                fuel: usage.fuel,
                memory: usage.peak_memory_bytes,
            }
        }
        Err(failure) => {
            let usage = failure.usage.unwrap_or_default();
            let refusal = match *failure.error {
                BrokerHostError::ProviderFailure { stderr, .. } => stderr,
                error => format!("the call died: {error:?}"),
            };
            Answer {
                text: text + &refusal,
                aside: String::new(),
                failed: true,
                files: Vec::new(),
                derived: None,
                fuel: usage.fuel,
                memory: usage.peak_memory_bytes,
            }
        }
    }
}

fn contents(file: &std::fs::File) -> Vec<u8> {
    use std::os::unix::fs::FileExt;
    let mut bytes = vec![0; file.metadata().expect("metadata").len() as usize];
    file.read_exact_at(&mut bytes, 0).expect("the whole file");
    bytes
}

fn authorize(capability: &str, input: serde_json::Value) -> AuthorizedInvocation {
    let proposed = ProposedInvocation::new(
        "raster-fixture".parse().expect("an id"),
        capability.parse().expect("a capability"),
        Actor::Agent {
            agent: "fixture-agent".parse().expect("an agent"),
        },
        TraceId::new([1; 16]).expect("a trace"),
        input,
    );
    let constraints = ExecutionConstraints {
        timeout_ms: TIMEOUT.as_millis() as u64,
        asset: Some(AssetConstraints {
            attach: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    AuthorizationGate::new()
        .authorize(
            proposed,
            "raster".parse().expect("a provider"),
            "fixture".into(),
            "fixture".parse().expect("a principal"),
            "a".repeat(64),
            constraints,
        )
        .expect("authorized")
}
