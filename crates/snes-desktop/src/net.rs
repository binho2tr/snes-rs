//! Pedidos à internet, sem pressa: um por vez para cada serviço, com espaço
//! entre eles, e respeitando quando o servidor pede para esperar.

use std::error::Error;
use std::io;
use std::time::{Duration, Instant};

use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

/// Maior resposta aceita. O banco de jogos tem menos de 1 MB por arquivo.
const LIMIT: u64 = 16 << 20;

pub struct Client {
    agent: Agent,
    /// Tempo mínimo entre dois pedidos.
    interval: Duration,
    last: Option<Instant>,
}

pub enum Reply {
    Found(Vec<u8>),
    Missing,
    /// O servidor pediu para voltar depois.
    Wait(Duration),
}

impl Client {
    pub fn new(interval: Duration) -> Self {
        // O TLS e os certificados são os do sistema.
        let tls = TlsConfig::builder()
            .provider(TlsProvider::NativeTls)
            .root_certs(RootCerts::PlatformVerifier)
            .build();
        let config = Agent::config_builder()
            .tls_config(tls)
            .timeout_global(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            .user_agent(concat!("snes-rs/", env!("CARGO_PKG_VERSION"), " (emulador para desktop)"))
            .build();
        Self { agent: config.into(), interval, last: None }
    }

    /// Quanto falta para o próximo pedido poder sair.
    pub fn delay(&self) -> Duration {
        let elapsed = self.last.map_or(self.interval, |last| last.elapsed());
        self.interval.saturating_sub(elapsed)
    }

    pub fn get(&mut self, url: &str, query: &[(&str, &str)]) -> Result<Reply, Box<dyn Error>> {
        self.last = Some(Instant::now());
        let mut response = self.agent.get(url).query_pairs(query.iter().copied()).call()?;
        let status = response.status().as_u16();
        match status {
            200 => Ok(Reply::Found(response.body_mut().with_config().limit(LIMIT).read_to_vec()?)),
            404 | 410 => Ok(Reply::Missing),
            429 | 503 => {
                let header = response.headers().get("retry-after");
                let seconds = header.and_then(|v| v.to_str().ok()?.trim().parse().ok());
                Ok(Reply::Wait(Duration::from_secs(seconds.unwrap_or(60_u64).clamp(5, 600))))
            }
            _ => Err(io::Error::other(format!("o servidor respondeu {status}")).into()),
        }
    }
}

/// Codifica um trecho do caminho de um endereço.
pub fn encode(text: &str) -> String {
    let mut encoded = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}
