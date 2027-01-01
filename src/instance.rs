use plugin_toolkit::contract::config::OrcaEnv;
use plugin_toolkit::instances::{instances, InstanceConfig, PluginInstance};
use plugin_toolkit::prelude::*;
use plugin_toolkit::secrets::get_required;
use plugin_toolkit::tool_manifest::minimal_ctx;

use crate::api::Abs;

#[orca::object]
pub struct AudiobookshelfInstance {
    pub base_url: String,
}

impl InstanceConfig for AudiobookshelfInstance {
    const PLUGIN: &'static str = "audiobookshelf";
}

fn first_enabled() -> Result<Option<PluginInstance<AudiobookshelfInstance>>> {
    let mut ctx = minimal_ctx(OrcaEnv::default());
    ctx.set_plugin_principal(AudiobookshelfInstance::PLUGIN);
    Ok(instances::<AudiobookshelfInstance>(&ctx)?
        .into_iter()
        .filter(|i| i.enabled)
        .min_by(|a, b| a.name.cmp(&b.name)))
}

pub fn connect_to(instance: &PluginInstance<AudiobookshelfInstance>) -> Result<Abs> {
    let decl = instance
        .secrets
        .get("token")
        .ok_or_else(|| anyhow!("audiobookshelf instance `{}` has no `token` secret", instance.name))?;
    let token = get_required(&decl.path.to_string())?;
    Abs::new(&instance.config.base_url, &token)
}

pub fn connect() -> Result<Abs> {
    let instance =
        first_enabled()?.ok_or_else(|| anyhow!("no enabled audiobookshelf instance"))?;
    connect_to(&instance)
}
