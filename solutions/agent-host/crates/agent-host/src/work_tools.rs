use agent_work::{AgentChoice, AgentWork, SendWork, StartWork};
use serde_json::Value;

fn text<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args[key]
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn owned(args: &Value, key: &str) -> Option<String> {
    text(args, key).map(str::to_owned)
}

fn new_key() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub async fn call(work: &dyn AgentWork, name: &str, args: &Value) -> Result<Value, String> {
    let id = || text(args, "thread_id").ok_or_else(|| "thread_id is required".to_owned());
    let answer = match name {
        "bb_thread_start" => work
            .start(StartWork {
                target: owned(args, "project"),
                agent: AgentChoice {
                    provider: owned(args, "provider"),
                    model: owned(args, "model"),
                    effort: owned(args, "reasoning_level"),
                    machine: owned(args, "machine"),
                },
                title: owned(args, "title"),
                text: owned(args, "prompt").unwrap_or_default(),
                idempotency_key: new_key(),
            })
            .await
            .map(|started| started.detail),
        "bb_thread_status" => work.status(id()?).await.map(|status| status.detail),
        "bb_thread_send" => work
            .send(SendWork {
                id: id()?.to_owned(),
                text: owned(args, "text").ok_or("text is required")?,
                idempotency_key: new_key(),
            })
            .await
            .map(|sent| sent.detail),
        "bb_thread_result" => {
            let after = args["after_seq"].as_u64().unwrap_or_default();
            work.result(id()?, i64::try_from(after).unwrap_or(i64::MAX))
                .await
                .map(|result| result.detail)
        }
        "bb_thread_stop" => work.stop(id()?).await,
        other => return Err(format!("unknown tool {other}")),
    };
    answer.map_err(|error| error.message)
}
