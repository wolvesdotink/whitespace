//! The program `ws-load`; see `docs/load-tests.md`.

use std::sync::Arc;
use std::time::Duration;

use sqlx::PgPool;
use ws_load::{Fault, Hub, fill, look, run};

const USAGE: &str = "ws-load fill ACCOUNTS [thin] [VIDEO.mp4]
ws-load look
ws-load run PEOPLE,MORE,MOST MINUTES [COMMAND ...]
WS_LOAD_HUB names the hub, such as 127.0.0.1:8080, and DATABASE_URL its database.";

#[tokio::main]
async fn main() -> Result<(), Fault> {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    // No default: a hub that people use listens on the usual port.
    let set = |name| std::env::var(name).map_err(|_| format!("set {name}\n{USAGE}"));
    let hub = async { Hub::at(set("WS_LOAD_HUB")?.parse()?).await.map(Arc::new) };
    let pool = async { Ok::<_, Fault>(PgPool::connect(&set("DATABASE_URL")?).await?) };
    match words[..] {
        ["fill", accounts, ref more @ ..] => {
            let (thin, video) = match more {
                ["thin", video @ ..] => (true, video),
                video => (false, video),
            };
            let clip = include_bytes!("../../../crates/modules/media/tests/fixtures/posted.mp4");
            let video = video.first().map_or(Ok(clip.to_vec()), std::fs::read)?;
            fill(&pool.await?, &hub.await?, accounts.parse()?, thin, &video).await
        }
        ["look"] => look(&pool.await?, &hub.await?).await,
        ["run", people, minutes, ref beside @ ..] => {
            let people: Result<Vec<u32>, _> = people.split(',').map(str::parse).collect();
            let length = Duration::from_secs(minutes.parse::<u64>()? * 60);
            run(&pool.await?, &hub.await?, &people?, length, beside).await
        }
        _ => Err(USAGE.into()),
    }
}
