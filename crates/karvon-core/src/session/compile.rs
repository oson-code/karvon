use std::collections::{BTreeMap, BTreeSet};

use super::error::SessionError;
use crate::{
    config::{self, Prepared, Report, Section, Settings, Source, Traffic},
    engine::Sidecar,
};

/// A config the engine has accepted.
#[derive(Debug, Clone)]
pub(super) struct Compiled {
    pub(super) config: String,
    pub(super) port: u16,
    pub(super) traffic: Traffic,
    pub(super) group_names: Vec<String>,
    pub(super) report: Report,
}

/// Turns a profile into a config the engine accepts, without the nodes it refuses.
///
/// This blocks while it asks the engine.
pub(super) fn compile(
    sidecar: &Sidecar,
    plugins: &BTreeMap<String, String>,
    settings: &Settings,
    profile: &str,
    provider_nodes: &BTreeMap<String, Vec<Section>>,
) -> Result<Compiled, SessionError> {
    let prepare = |rejected: &BTreeSet<String>| {
        let source = Source {
            profile,
            overrides: &[],
            provider_nodes,
            plugins,
            rejected,
        };
        config::prepare(source, settings)
    };
    let mut prepared = prepare(&BTreeSet::new())?;
    if let Some(complaint) = sidecar.complaint(&prepared.to_json())? {
        let rejected = config::find_rejected_nodes(&prepared, |config| {
            sidecar
                .complaint(config)
                .map(|complaint| complaint.is_none())
        })?;
        if rejected.is_empty() {
            return Err(SessionError::Refused(complaint));
        }
        prepared = prepare(&rejected)?;
        if let Some(complaint) = sidecar.complaint(&prepared.to_json())? {
            return Err(SessionError::Refused(complaint));
        }
    }
    Ok(accepted(&prepared, settings))
}

fn accepted(prepared: &Prepared, settings: &Settings) -> Compiled {
    Compiled {
        config: prepared.to_json(),
        port: settings.mixed_port,
        traffic: settings.traffic,
        group_names: prepared.groups().map(Into::into).collect(),
        report: prepared.report().clone(),
    }
}
