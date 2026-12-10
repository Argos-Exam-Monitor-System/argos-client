//! Adaptador de ensaio da aplicação. Usa o mesmo Agent da bandeja; entrada por stdin.
//! Tokens não entram em argumentos, arquivos ou saída. Não distribuir com o MSI.
//! Os prints dos ensaios (T25) são sintéticos: desenhados aqui, nunca lidos da tela.
use argos_client::agent::{Agent, AgentError, Api, Secret};
use argos_common::{EnrollmentRequest, Observation};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{self, BufRead, Write},
    path::Path,
    time::{Duration, SystemTime},
};

fn string<'a>(value: &'a Value, key: &str) -> Result<&'a str, AgentError> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or(AgentError::Invalid)
}
fn authenticate(agent: &Agent, input: &Value) -> Result<(), AgentError> {
    let token = string(input, "token")?;
    let payload = token.split('.').nth(1).ok_or(AgentError::Login)?;
    let bytes = URL_SAFE_NO_PAD
        .decode(payload)
        .map_err(|_| AgentError::Login)?;
    let claims: Value = serde_json::from_slice(&bytes).map_err(|_| AgentError::Login)?;
    let issuer = string(&claims, "iss")?;
    let subject = string(&claims, "sub")?;
    let owner = hex::encode(Sha256::digest(format!("{issuer}\n{subject}").as_bytes()));
    let expires = if let Some(seconds) = input.get("expires_in").and_then(Value::as_i64) {
        if seconds < 0 {
            SystemTime::UNIX_EPOCH
        } else {
            SystemTime::now()
                .checked_add(Duration::from_secs(seconds as u64))
                .ok_or(AgentError::Invalid)?
        }
    } else {
        SystemTime::UNIX_EPOCH
            .checked_add(Duration::from_secs(
                claims
                    .get("exp")
                    .and_then(Value::as_u64)
                    .ok_or(AgentError::Login)?,
            ))
            .ok_or(AgentError::Invalid)?
    };
    agent.set_token(&owner, Secret::new(token.into()), expires)
}
async fn execute(agent: &std::sync::Arc<Agent>, input: Value) -> Result<Value, AgentError> {
    match string(&input, "command")? {
        "authenticate" => {
            authenticate(agent, &input)?;
            Ok(json!({"ok":true}))
        }
        "enroll" => {
            let request: EnrollmentRequest =
                serde_json::from_value(input.get("request").cloned().ok_or(AgentError::Invalid)?)
                    .map_err(|_| AgentError::Invalid)?;
            let response = agent.enroll(&request).await?;
            Ok(json!({"ok":true,"enrollment":response}))
        }
        "heartbeat" => {
            agent.heartbeat().await?;
            Ok(json!({"ok":true}))
        }
        "record" => {
            let data = input
                .get("data")
                .and_then(Value::as_object)
                .cloned()
                .ok_or(AgentError::Invalid)?;
            let event = agent
                .record(Observation::new(string(&input, "type")?, data))
                .await?;
            Ok(
                json!({"ok":true,"id":event.fields.id,"sequence":event.fields.sequence,"hmac":event.hmac}),
            )
        }
        "record_print" => {
            let data = input
                .get("data")
                .and_then(Value::as_object)
                .cloned()
                .ok_or(AgentError::Invalid)?;
            let seed = input.get("seed").and_then(Value::as_u64).unwrap_or(0);
            let jpeg = synthetic_print(seed).ok_or(AgentError::Invalid)?;
            let event = agent
                .record_with_print(Observation::new(string(&input, "type")?, data), Some(&jpeg))
                .await?;
            Ok(
                json!({"ok":true,"id":event.fields.id,"sequence":event.fields.sequence,"hmac":event.hmac,
                "evidence_id":event.fields.evidence_id,"evidence_sha256":event.fields.evidence_sha256,"size":jpeg.len()}),
            )
        }
        "flush" => Ok(json!({"ok":true,"sent":agent.flush().await?})),
        "flush_prints" => Ok(json!({"ok":true,"sent":agent.flush_prints().await?})),
        "view" => {
            let view = agent.view().await?;
            Ok(
                json!({"ok":true,"status":format!("{:?}",view.status),"connection_id":view.connection_id,"participation_id":view.participation_id,
            "deadline":view.deadline,"pending":view.pending,"pending_prints":view.pending_prints,"blacklist_version":view.blacklist_version,"login_required":view.login_required,"issue":view.issue}),
            )
        }
        "leave" => {
            agent.leave().await?;
            Ok(json!({"ok":true}))
        }
        "resume_offline" => Ok(
            json!({"ok":true,"resumed":agent.resume_offline(string(&input, "windows_user")?).await?}),
        ),
        "purge" => Ok(json!({"ok":true,"removed":agent.purge().await?})),
        "start_sender" => {
            tokio::spawn(std::sync::Arc::clone(agent).run_sender());
            Ok(json!({"ok":true}))
        }
        _ => Err(AgentError::Invalid),
    }
}
/// Print sintético de 640×360: um degradê que muda com `seed`, para cada print ter
/// outro hash. Passa pelo mesmo codificador da captura real.
#[cfg(windows)]
fn synthetic_print(seed: u64) -> Option<Vec<u8>> {
    let (width, height) = (640u32, 360u32);
    let shift = (seed % 251) as u8;
    let pixels: Vec<u8> = (0..width * height)
        .flat_map(|i| {
            let (x, y) = ((i % width) as u8, (i / width) as u8);
            [x.wrapping_add(shift), y, shift.wrapping_mul(3), 0]
        })
        .collect();
    argos_collectors::encode_print(&pixels, width, height).map(|shot| shot.jpeg)
}
#[cfg(not(windows))]
fn synthetic_print(_seed: u64) -> Option<Vec<u8>> {
    None
}
#[tokio::main]
async fn main() {
    if run().await.is_err() {
        eprintln!("Não foi possível executar o ensaio do protocolo.");
        std::process::exit(1);
    }
}
async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let stdin = io::stdin();
    let mut lines = stdin.lock().lines();
    let initial = lines.next().ok_or("entrada ausente")??;
    if initial.len() > 1_048_576 {
        return Err("entrada excessiva".into());
    }
    let config: Value = serde_json::from_str(&initial)?;
    let agent = Agent::open(
        Api::new(string(&config, "api")?)?,
        Path::new(string(&config, "directory")?),
    )?;
    // Homologação do núcleo instalado, mantendo a fila sintética separada do perfil.
    if let Some(lock) = config.get("update_lock").and_then(Value::as_str) {
        agent
            .configure_update_lock(Path::new(lock), string(&config, "windows_user")?)
            .await?;
    }
    tokio::spawn(std::sync::Arc::clone(&agent).run_heartbeats());
    println!("{{\"ok\":true}}");
    io::stdout().flush()?;
    for line in lines {
        let line = line?;
        let response = if line.len() > 1_048_576 {
            json!({"ok":false,"kind":"invalid"})
        } else {
            match serde_json::from_str::<Value>(&line) {
                Ok(input) => {
                    if input.get("command").and_then(Value::as_str) == Some("quit") {
                        break;
                    }
                    match execute(&agent, input).await {
                        Ok(result) => result,
                        Err(error) => {
                            json!({"ok":false,"kind":match &error{AgentError::Unauthorized=>"unauthorized",AgentError::Login=>"login",AgentError::Queue(_)=>"queue",AgentError::Api(_)=>"api",AgentError::Invalid=>"invalid",AgentError::Pending=>"pending",AgentError::Updating=>"updating",AgentError::UpdateProtection=>"update_protection"},"http":match error{AgentError::Api(error)=>error.status,_=>0}})
                        }
                    }
                }
                Err(_) => json!({"ok":false,"kind":"invalid"}),
            }
        };
        println!("{response}");
        io::stdout().flush()?;
    }
    Ok(())
}
