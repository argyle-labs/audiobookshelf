plugin_toolkit::instrument::bootstrap!();

use plugin_toolkit::media::MediaType;
use plugin_toolkit::plugin::PluginServer;

fn main() -> plugin_toolkit::anyhow::Result<()> {
    PluginServer::named("audiobookshelf", plugin_toolkit::plugin_version!())
        .tools(["audiobookshelf."])
        .service(audiobookshelf::AudiobookshelfBackend::new("audiobookshelf"))
        .media(audiobookshelf::AbsMedia::served(MediaType::Audiobooks))
        .media(audiobookshelf::AbsMedia::served(MediaType::Podcasts))
        .instance_config::<audiobookshelf::instance::AudiobookshelfInstance>()
        .serve()
}
