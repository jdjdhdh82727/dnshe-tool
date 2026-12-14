use futures_util::TryFutureExt;

use anyhow::{bail, Context, Result};
use clap::Arg;
use cli_engine::{
    BuildInfo, Cli, CliConfig, CommandResult, CommandSpec, GroupSpec,
    Module, RuntimeCommandSpec, RuntimeGroupSpec,
};
use reqwest::{Client, Method};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{
    collections::HashMap,
    fs,
    io::{self, Write},
    path::PathBuf,
};

const APP: &str = "dnshe-tool";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const BASE: &str = "https://api005.dnshe.com/index.php?m=domain_hub";

#[derive(Debug, Default, Serialize, Deserialize, Clone)]
struct Credentials {
    #[serde(default)]
    api_key: String,
    #[serde(default)]
    api_secret: String,
    #[serde(default)]
    ddns_token: String,
}

fn config_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".config")
        .join(APP)
}

fn config_file() -> PathBuf {
    config_dir().join("config.json")
}

fn load_config() -> Credentials {
    fs::read_to_string(config_file())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_config(config: &Credentials) -> Result<()> {
    fs::create_dir_all(config_dir())?;

    let path = config_file();
    fs::write(&path, serde_json::to_vec_pretty(config)?)?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    }

    Ok(())
}

fn credentials() -> Result<Credentials> {
    let mut config = load_config();

    if let Ok(value) = std::env::var("DNSHE_API_KEY") {
        config.api_key = value;
    }

    if let Ok(value) = std::env::var("DNSHE_API_SECRET") {
        config.api_secret = value;
    }

    if let Ok(value) = std::env::var("DNSHE_DDNS_TOKEN") {
        config.ddns_token = value;
    }

    if config.api_key.is_empty() || config.api_secret.is_empty() {
        bail!("Not logged in. Run: dnshe-tool auth login");
    }

    Ok(config)
}

fn prompt(label: &str) -> Result<String> {
    print!("{label}");
    io::stdout().flush()?;

    let mut value = String::new();
    io::stdin().read_line(&mut value)?;

    Ok(value.trim().to_string())
}

fn argument(args: &HashMap<String, Value>, name: &str) -> String {
    args.get(name)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn optional_argument(args: &HashMap<String, Value>, name: &str) -> Option<String> {
    args.get(name)
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn body_argument(args: &HashMap<String, Value>) -> Result<Option<Value>> {
    match optional_argument(args, "data") {
        Some(value) => {
            let parsed = serde_json::from_str(&value)
                .context("--data must contain valid JSON")?;
            Ok(Some(parsed))
        }
        None => Ok(None),
    }
}

fn insert_if_present(
    map: &mut Map<String, Value>,
    key: &str,
    value: Option<String>,
) {
    if let Some(value) = value {
        if !value.is_empty() {
            map.insert(key.to_string(), json!(value));
        }
    }
}

fn make_object(
    args: &HashMap<String, Value>,
    fields: &[(&str, &str)],
) -> Value {
    let mut map = Map::new();

    for (argument_name, body_name) in fields {
        insert_if_present(
            &mut map,
            body_name,
            optional_argument(args, argument_name),
        );
    }

    Value::Object(map)
}

async fn api(
    endpoint: &str,
    action: Option<&str>,
    method: Method,
    params: Value,
    body: Option<Value>,
    authenticated: bool,
    extra_headers: Vec<(String, String)>,
) -> Result<Value> {
    let client = Client::builder()
        .user_agent(format!("{APP}/{VERSION}"))
        .build()?;

    let mut url = reqwest::Url::parse(BASE)?;
    url.query_pairs_mut().append_pair("endpoint", endpoint);

    if let Some(action) = action {
        url.query_pairs_mut().append_pair("action", action);
    }

    if let Some(object) = params.as_object() {
        for (key, value) in object {
            if !value.is_null() {
                let value = match value {
                    Value::String(s) => s.clone(),
                    _ => value.to_string(),
                };

                url.query_pairs_mut().append_pair(key, &value);
            }
        }
    }

    let mut request = client.request(method, url);

    if authenticated {
        let config = credentials()?;

        request = request
            .header("X-API-Key", config.api_key)
            .header("X-API-Secret", config.api_secret);
    }

    for (name, value) in extra_headers {
        request = request.header(name, value);
    }

    if let Some(body) = body {
        request = request.json(&body);
    }

    let response = request.send().await?;
    let status = response.status();
    let text = response.text().await?;

    let result: Value = serde_json::from_str(&text)
        .unwrap_or_else(|_| json!({ "response": text }));

    if !status.is_success() {
        bail!("HTTP {}: {}", status, result);
    }

    Ok(result)
}

fn command<F, Fut>(
    name: &'static str,
    description: &'static str,
    arguments: Vec<Arg>,
    handler: F,
) -> RuntimeCommandSpec
where
    F: Fn(
            cli_engine::CredentialResolver,
            HashMap<String, Value>,
        ) -> Fut
        + Clone
        + Send
        + Sync
        + 'static,
    Fut: std::future::Future<Output = Result<CommandResult>>
        + Send
        + 'static,
{
    let mut spec = CommandSpec::new(name, description)
        .with_system(APP)
        .no_auth(true);

    for arg in arguments {
        spec = spec.with_arg(arg);
    }

    RuntimeCommandSpec::new(spec, move |_credential, args| {
        handler.clone()(_credential, args.into_iter().collect()).map_err(|e| cli_engine::CliCoreError::message(e.to_string()))
    })
}

fn option(name: &'static str) -> Arg {
    Arg::new(name)
        .long(name.replace('_', "-"))
        .value_name("VALUE")
        .required(false)
}

fn required_option(name: &'static str) -> Arg {
    Arg::new(name)
        .long(name.replace('_', "-"))
        .value_name("VALUE")
        .required(true)
}

fn json_result(value: Value) -> Result<CommandResult> {
    Ok(CommandResult::new(value))
}

fn auth_module() -> Module {
    let login = command(
        "login",
        "Login and save DNSHE API credentials",
        vec![],
        |_credential, _args| async move {
            let mut config = load_config();

            config.api_key = match std::env::var("DNSHE_API_KEY") {
                Ok(value) => value,
                Err(_) => prompt("DNSHE API Key: ")?,
            };

            config.api_secret = match std::env::var("DNSHE_API_SECRET") {
                Ok(value) => value,
                Err(_) => prompt("DNSHE API Secret: ")?,
            };

            config.ddns_token = match std::env::var("DNSHE_DDNS_TOKEN") {
                Ok(value) => value,
                Err(_) => prompt("DNSHE DDNS Token (optional): ")?,
            };

            if config.api_key.is_empty() || config.api_secret.is_empty() {
                bail!("API key and secret are required");
            }

            save_config(&config)?;

            json_result(json!({
                "success": true,
                "message": "DNSHE credentials saved"
            }))
        },
    );

    let status = command(
        "status",
        "Show local authentication status",
        vec![],
        |_credential, _args| async move {
            let config = load_config();

            json_result(json!({
                "provider": APP,
                "api_key": if !std::env::var("DNSHE_API_KEY").unwrap_or(config.api_key).is_empty() {
                    "Configured"
                } else {
                    "Missing"
                },
                "api_secret": if !std::env::var("DNSHE_API_SECRET").unwrap_or(config.api_secret).is_empty() {
                    "Configured"
                } else {
                    "Missing"
                },
                "ddns_token": if !std::env::var("DNSHE_DDNS_TOKEN").unwrap_or(config.ddns_token).is_empty() {
                    "Configured"
                } else {
                    "Missing"
                }
            }))
        },
    );

    let logout = command(
        "logout",
        "Remove saved credentials",
        vec![],
        |_credential, _args| async move {
            match fs::remove_file(config_file()) {
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }

            json_result(json!({
                "success": true,
                "message": "Saved credentials removed"
            }))
        },
    );

    Module::new("Authentication", move |_context| {
        RuntimeGroupSpec::new(
            GroupSpec::new("auth", "DNSHE authentication")
        )
        .with_command(login.clone())
        .with_command(status.clone())
        .with_command(logout.clone())
    })
}

fn domains_module() -> Module {
    let list = command(
        "list",
        "List subdomains",
        vec![
            option("search"),
            option("rootdomain"),
            option("status"),
            option("sort_by"),
            option("sort_dir"),
            option("per_page"),
            option("cursor_id"),
            option("fields"),
        ],
        |_credential, args| async move {
            let mut params = Map::new();

            for (arg, key) in [
                ("search", "search"),
                ("rootdomain", "rootdomain"),
                ("status", "status"),
                ("sort_by", "sort_by"),
                ("sort_dir", "sort_dir"),
                ("per_page", "per_page"),
                ("cursor_id", "cursor_id"),
                ("fields", "fields"),
            ] {
                insert_if_present(
                    &mut params,
                    key,
                    optional_argument(&args, arg),
                );
            }

            let result = api(
                "subdomains",
                Some("list"),
                Method::GET,
                Value::Object(params),
                None,
                true,
                vec![],
            ).await?;

            json_result(result)
        },
    );

    let create = command(
        "create",
        "Register a subdomain",
        vec![option("subdomain"), option("domain")],
        |_credential, args| async move {
            let subdomain = optional_argument(&args, "subdomain")
                .map(Ok)
                .unwrap_or_else(|| prompt("Subdomain: "))?;

            let domain = optional_argument(&args, "domain")
                .map(Ok)
                .unwrap_or_else(|| prompt("Root domain: "))?;

            let result = api(
                "subdomains",
                Some("create"),
                Method::POST,
                json!({}),
                Some(json!({
                    "subdomain": subdomain,
                    "domain": domain
                })),
                true,
                vec![],
            ).await?;

            json_result(result)
        },
    );

    let get = command(
        "get",
        "Get subdomain details and DNS records",
        vec![required_option("id")],
        |_credential, args| async move {
            let result = api(
                "subdomains",
                Some("get"),
                Method::GET,
                json!({
                    "subdomain_id": argument(&args, "id")
                }),
                None,
                true,
                vec![],
            ).await?;

            json_result(result)
        },
    );

    let renew = command(
        "renew",
        "Renew a subdomain",
        vec![required_option("id")],
        |_credential, args| async move {
            let result = api(
                "subdomains",
                Some("renew"),
                Method::POST,
                json!({}),
                Some(json!({
                    "subdomain_id": argument(&args, "id")
                })),
                true,
                vec![],
            ).await?;

            json_result(result)
        },
    );

    let delete = command(
        "delete",
        "Delete a subdomain",
        vec![
            required_option("id"),
            Arg::new("yes").long("yes").action(clap::ArgAction::SetTrue),
        ],
        |_credential, args| async move {
            let id = argument(&args, "id");

            if !args.get("yes").and_then(Value::as_bool).unwrap_or(false) {
                let answer = prompt(&format!(
                    "Delete subdomain {id}? (yes/no): "
                ))?;

                if answer.to_lowercase() != "yes" {
                    return json_result(json!({
                        "cancelled": true
                    }));
                }
            }

            let result = api(
                "subdomains",
                Some("delete"),
                Method::POST,
                json!({}),
                Some(json!({ "subdomain_id": id })),
                true,
                vec![],
            ).await?;

            json_result(result)
        },
    );

    Module::new("Domain Management", move |_context| {
        RuntimeGroupSpec::new(
            GroupSpec::new("domains", "Manage subdomains")
        )
        .with_command(list.clone())
        .with_command(create.clone())
        .with_command(get.clone())
        .with_command(renew.clone())
        .with_command(delete.clone())
    })
}

fn dns_module() -> Module {
    let list = command(
        "list",
        "List DNS records",
        vec![required_option("id")],
        |_credential, args| async move {
            let result = api(
                "dns_records",
                Some("list"),
                Method::GET,
                json!({
                    "subdomain_id": argument(&args, "id")
                }),
                None,
                true,
                vec![],
            ).await?;

            json_result(result)
        },
    );

    let create = command(
        "create",
        "Create DNS record",
        vec![option("data")],
        |_credential, args| async move {
            let body = match body_argument(&args)? {
                Some(value) => value,
                None => json!({
                    "subdomain_id": prompt("Subdomain ID: ")?,
                    "type": prompt("Record type (A/AAAA/CNAME/MX/TXT/NS/SRV/CAA): ")?,
                    "name": prompt("Record name (@ for root): ")?,
                    "content": prompt("Record content: ")?
                }),
            };

            let result = api(
                "dns_records",
                Some("create"),
                Method::POST,
                json!({}),
                Some(body),
                true,
                vec![],
            ).await?;

            json_result(result)
        },
    );

    let update = command(
        "update",
        "Modify DNS record",
        vec![option("data")],
        |_credential, args| async move {
            let body = match body_argument(&args)? {
                Some(value) => value,
                None => json!({
                    "id": prompt("Record ID: ")?,
                    "type": prompt("Record type: ")?,
                    "content": prompt("Record content: ")?,
                    "ttl": prompt("TTL: ")?.parse::<u64>().unwrap_or(600)
                }),
            };

            let result = api(
                "dns_records",
                Some("modify"),
                Method::POST,
                json!({}),
                Some(body),
                true,
                vec![],
            ).await?;

            json_result(result)
        },
    );

    let delete = command(
        "delete",
        "Delete DNS record",
        vec![
            option("id"),
            option("record_id"),
            Arg::new("yes").long("yes").action(clap::ArgAction::SetTrue),
        ],
        |_credential, args| async move {
            let id = optional_argument(&args, "id");
            let record_id = optional_argument(&args, "record_id");

            let body = if let Some(id) = id {
                json!({ "id": id })
            } else if let Some(record_id) = record_id {
                json!({ "record_id": record_id })
            } else {
                bail!("Provide --id or --record-id");
            };

            if !args.get("yes").and_then(Value::as_bool).unwrap_or(false) {
                if prompt("Delete this DNS record? (yes/no): ")?
                    .to_lowercase() != "yes"
                {
                    return json_result(json!({ "cancelled": true }));
                }
            }

            let result = api(
                "dns_records",
                Some("delete"),
                Method::POST,
                json!({}),
                Some(body),
                true,
                vec![],
            ).await?;

            json_result(result)
        },
    );

    Module::new("DNS Management", move |_context| {
        RuntimeGroupSpec::new(
            GroupSpec::new("dns", "Manage DNS records")
        )
        .with_command(list.clone())
        .with_command(create.clone())
        .with_command(update.clone())
        .with_command(delete.clone())
    })
}

fn ddns_module() -> Module {
    let update = command(
        "update",
        "Update dynamic IP",
        vec![option("ip")],
        |_credential, args| async move {
            let config = load_config();

            let token = std::env::var("DNSHE_DDNS_TOKEN")
                .unwrap_or(config.ddns_token);

            if token.is_empty() {
                bail!("Missing DNSHE DDNS token");
            }

            let ip = optional_argument(&args, "ip");

            let headers = if ip.is_some() {
                vec![("X-DDNS-Token".into(), token)]
            } else {
                vec![("Authorization".into(), format!("Bearer {token}"))]
            };

            let body = ip.map(|ip| json!({ "ip": ip }));

            let result = api(
                "ddns",
                Some("update"),
                Method::POST,
                json!({}),
                body,
                false,
                headers,
            ).await?;

            json_result(result)
        },
    );

    Module::new("Dynamic DNS", move |_context| {
        RuntimeGroupSpec::new(
            GroupSpec::new("ddns", "Dynamic DNS")
        )
        .with_command(update.clone())
    })
}

fn keys_module() -> Module {
    let list = command(
        "list",
        "List API keys",
        vec![],
        |_credential, _args| async move {
            let result = api(
                "keys",
                Some("list"),
                Method::GET,
                json!({}),
                None,
                true,
                vec![],
            ).await?;

            json_result(result)
        },
    );

    let create = command(
        "create",
        "Create API key",
        vec![option("name"), option("whitelist")],
        |_credential, args| async move {
            let name = optional_argument(&args, "name")
                .map(Ok)
                .unwrap_or_else(|| prompt("Key name: "))?;

            let whitelist = optional_argument(&args, "whitelist")
                .unwrap_or_default();

            let result = api(
                "keys",
                Some("create"),
                Method::POST,
                json!({}),
                Some(json!({
                    "key_name": name,
                    "ip_whitelist": whitelist
                })),
                true,
                vec![],
            ).await?;

            json_result(result)
        },
    );

    let regenerate = command(
        "regenerate",
        "Regenerate API key",
        vec![required_option("id")],
        |_credential, args| async move {
            let result = api(
                "keys",
                Some("regenerate"),
                Method::POST,
                json!({}),
                Some(json!({
                    "key_id": argument(&args, "id")
                })),
                true,
                vec![],
            ).await?;

            json_result(result)
        },
    );

    let delete = command(
        "delete",
        "Delete API key",
        vec![
            required_option("id"),
            Arg::new("yes").long("yes").action(clap::ArgAction::SetTrue),
        ],
        |_credential, args| async move {
            if !args.get("yes").and_then(Value::as_bool).unwrap_or(false) {
                if prompt("Delete API key? (yes/no): ")?
                    .to_lowercase() != "yes"
                {
                    return json_result(json!({ "cancelled": true }));
                }
            }

            let result = api(
                "keys",
                Some("delete"),
                Method::POST,
                json!({}),
                Some(json!({
                    "key_id": argument(&args, "id")
                })),
                true,
                vec![],
            ).await?;

            json_result(result)
        },
    );

    Module::new("API Key Management", move |_context| {
        RuntimeGroupSpec::new(
            GroupSpec::new("keys", "Manage API keys")
        )
        .with_command(list.clone())
        .with_command(create.clone())
        .with_command(regenerate.clone())
        .with_command(delete.clone())
    })
}

fn gifts_module() -> Module {
    let list = command(
        "list",
        "List domain gifts",
        vec![],
        |_credential, _args| async move {
            let result = api(
                "gifts",
                Some("list"),
                Method::GET,
                json!({}),
                None,
                true,
                vec![],
            ).await?;

            json_result(result)
        },
    );

    let initiate = command(
        "initiate",
        "Initiate domain gift",
        vec![required_option("id")],
        |_credential, args| async move {
            let result = api(
                "gifts",
                Some("initiate"),
                Method::POST,
                json!({}),
                Some(json!({
                    "subdomain_id": argument(&args, "id")
                })),
                true,
                vec![],
            ).await?;

            json_result(result)
        },
    );

    let accept = command(
        "accept",
        "Accept domain gift",
        vec![option("code")],
        |_credential, args| async move {
            let code = optional_argument(&args, "code")
                .map(Ok)
                .unwrap_or_else(|| prompt("Gift code: "))?;

            let result = api(
                "gifts",
                Some("accept"),
                Method::POST,
                json!({}),
                Some(json!({ "code": code })),
                true,
                vec![],
            ).await?;

            json_result(result)
        },
    );

    let cancel = command(
        "cancel",
        "Cancel domain gift",
        vec![required_option("id")],
        |_credential, args| async move {
            let result = api(
                "gifts",
                Some("cancel"),
                Method::POST,
                json!({}),
                Some(json!({
                    "gift_id": argument(&args, "id")
                })),
                true,
                vec![],
            ).await?;

            json_result(result)
        },
    );

    Module::new("Domain Gifts", move |_context| {
        RuntimeGroupSpec::new(
            GroupSpec::new("domain-gifts", "Manage domain gifts")
        )
        .with_command(list.clone())
        .with_command(initiate.clone())
        .with_command(accept.clone())
        .with_command(cancel.clone())
    })
}

fn main_commands() -> Vec<RuntimeCommandSpec> {
    let quota = command(
        "quota",
        "Show account quota",
        vec![],
        |_credential, _args| async move {
            let result = api(
                "quota",
                None,
                Method::GET,
                json!({}),
                None,
                true,
                vec![],
            ).await?;

            json_result(result)
        },
    );

    let whois = command(
        "whois",
        "Look up domain WHOIS information",
        vec![required_option("domain")],
        |_credential, args| async move {
            let result = api(
                "whois",
                None,
                Method::GET,
                json!({
                    "domain": argument(&args, "domain")
                }),
                None,
                false,
                vec![],
            ).await?;

            json_result(result)
        },
    );

    vec![quota, whois]
}

#[tokio::main]
async fn main() {
    let mut config = CliConfig::new(
        APP,
        "DNSHE Domain Hub API CLI",
        APP,
    )
    .with_build(BuildInfo::new(VERSION))
    .with_module(auth_module())
    .with_module(domains_module())
    .with_module(dns_module())
    .with_module(ddns_module())
    .with_module(keys_module())
    .with_module(gifts_module());

    // Register root-level commands using the cli-engine command builder.
    for command in main_commands() {
        config = config.with_command(command);
    }

    let cli = Cli::new(config);
    let result = cli.execute().await;

    if result != std::process::ExitCode::SUCCESS {
        std::process::exit(if result == std::process::ExitCode::SUCCESS { 0 } else { 1 });
    }
}
