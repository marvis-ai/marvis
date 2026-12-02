//! Screen reading: intent detection plus the vision-model describe
//! call the ask chain's lazy multimodal fallback uses after a provider
//! rejects image input.

use tokio_util::sync::CancellationToken;

use crate::llm::{ChatMessage, LlmError, Provider, StreamReply};
use crate::prompts::attachment_prompt;

/// Lowercase substring table — keep it tight: short generic terms fire
/// on unrelated uses of "screen". ASCII terms match on lowercase;
/// CJK terms are unambiguous enough for `contains`.
const INTENT_KEYWORDS: &[&str] = &[
    "my screen",
    "this screen",
    "on screen",
    "the screen",
    "screenshot",
    "屏幕",
    "截图",
];

/// Deterministic screen-intent heuristic — `Cmd+Enter`/`withScreen`
/// bypasses this entirely (explicit flag on `ask_send`).
pub(crate) fn looks_like_screen_intent(text: &str) -> bool {
    let t = text.to_lowercase();
    INTENT_KEYWORDS.iter().any(|k| t.contains(k))
}

/// The turn's images (attachments plus any ambient frame) → one text
/// description — a silent intermediate read used by the ask chain when
/// the answering model rejects image input. All images ride one request
/// in pick order, with the question quoted so the read focuses on what
/// the ask needs. `Ok(None)` = cancelled; `Err` = provider failure (the
/// caller hands off to the next candidate).
pub(crate) async fn describe_images(
    provider: &dyn Provider,
    images: &[Vec<u8>],
    question: &str,
    cancel: &CancellationToken,
) -> Result<Option<StreamReply>, LlmError> {
    log::info!(
        "screen_read: attachment describe — {} image(s)",
        images.len()
    );
    let prompt = if question.trim().is_empty() {
        attachment_prompt().to_string()
    } else {
        format!(
            "{}\n\n<user_question>\n{}\n</user_question>",
            attachment_prompt(),
            question
        )
    };
    let msgs = vec![ChatMessage::user_with_images(prompt, images.to_vec())];
    let mut sink = |_: &str| {};
    tokio::select! {
        _ = cancel.cancelled() => {
            log::info!("screen_read: attachment describe cancelled");
            Ok(None)
        }
        r = provider.stream_chat(&msgs, &[], &mut sink) => match r {
            Ok(reply) => {
                let first = reply.full.trim().lines().next().unwrap_or("");
                match &reply.usage {
                    Some(u) => log::info!(
                        "screen_read: attachment description ({u:?}): {first}"
                    ),
                    None => log::info!(
                        "screen_read: attachment description: {first}"
                    ),
                }
                Ok(Some(reply))
            }
            Err(e) => {
                log::warn!("screen_read: attachment describe failed: {e}");
                Err(e)
            }
        },
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn intent_matches_screen_keywords() {
        for t in [
            "what's on my screen?",
            "read my screen",
            "can you see this screenshot",
            "看看我的屏幕",
            "截图看看",
            "屏幕上是什么",
        ] {
            assert!(super::looks_like_screen_intent(t), "missed: {t}");
        }
    }

    #[test]
    fn intent_ignores_unrelated_text() {
        for t in [
            "summarize the meeting",
            "what time is it",
            "fix the null check on line 4",
            "",
        ] {
            assert!(!super::looks_like_screen_intent(t), "false hit: {t}");
        }
    }

    #[test]
    fn intent_documents_accepted_false_positive() {
        // "the screen" is a keyword → this unrelated use also fires.
        // Acceptable: the cost is one extra screenshot read, not a
        // wrong answer. Locked in as a test so a matcher rewrite
        // revisits the trade-off deliberately.
        assert!(super::looks_like_screen_intent("clean the screen door"));
    }
}
