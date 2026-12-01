//! Generation with llama.cpp: the model is loaded once per run (memory-mapped), the request
//! goes through the model's chat template, and the structured part is constrained by a grammar
//! built from the JSON schema, so it always parses.

use crate::job::{Event, Job, Mode, SYSTEM_SLOT, USER_SLOT, json_fence_end, json_opening, strip_reasoning};
use anyhow::{Context, Result, anyhow};
use llama_cpp_2::context::LlamaContext;
use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::{LlamaChatMessage, LlamaModel};
use llama_cpp_2::sampling::LlamaSampler;
use llama_cpp_2::token::LlamaToken;
use llama_cpp_2::token::data::LlamaTokenData;
use llama_cpp_2::token::data_array::LlamaTokenDataArray;
use std::num::NonZeroU32;
use std::path::Path;
use std::time::Instant;

/// Tokens decoded per call while reading the request.
const BATCH: usize = 512;

/// The request does not fit in the context window.
#[derive(Debug)]
pub(crate) struct ContextOverflow {
    pub tokens: usize,
    pub n_ctx: u32,
}

impl std::fmt::Display for ContextOverflow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "request of {} tokens does not fit in a context of {}", self.tokens, self.n_ctx)
    }
}

impl std::error::Error for ContextOverflow {}

/// Threads for the CPU work: all cores but one (the live transcription of a meeting that
/// starts meanwhile keeps one), at most 8 (more rarely helps on laptops).
pub(crate) fn default_threads() -> u32 {
    let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    u32::try_from(n.saturating_sub(1).clamp(1, 8)).unwrap_or(1)
}

pub(crate) fn backend() -> Result<LlamaBackend> {
    let mut backend = LlamaBackend::init().map_err(|e| anyhow!("llama.cpp backend: {e}"))?;
    if std::env::var_os("STENO_LLM_DEBUG").is_none() {
        backend.void_logs();
    }
    Ok(backend)
}

pub(crate) fn load_model(backend: &LlamaBackend, path: &Path) -> Result<LlamaModel> {
    if !path.is_file() {
        anyhow::bail!("model not found: {}", path.display());
    }
    // Every layer on the GPU when there is one (Metal on Apple Silicon); none otherwise.
    let layers = if backend.supports_gpu_offload() { 999 } else { 0 };
    let params = LlamaModelParams::default().with_n_gpu_layers(layers);
    LlamaModel::load_from_file(backend, path, &params).map_err(|e| anyhow!("cannot load the model {}: {e}", path.display()))
}

/// The request as the model expects it, as tokens: its chat template is rendered around
/// placeholders, and only the template's own text may hold control tokens. The instructions and
/// the request (transcript, titles, documents: text Sténo did not write) are tokenized as plain
/// text, so a `[INST]`, `[SYSTEM_PROMPT]` or `</s>` written in them never becomes a real turn.
fn prompt_tokens(model: &LlamaModel, job: &Job) -> Result<Vec<LlamaToken>> {
    let vocab = model.vocab();
    let specials = special_strings(model);
    // Without a usable template: the plain text, its control strings broken all the same.
    let plain = |job: &Job| {
        let mut t = vocab.tokenize(b"", true, false);
        let text = crate::job::defang(&format!("{}\n\n{}\n\n", job.system.trim(), job.user.trim()), &specials);
        t.extend(vocab.tokenize(text.as_bytes(), false, false));
        t
    };
    let Ok(template) = model.chat_template(None) else { return Ok(plain(job)) };
    let mut messages = vec![];
    if !job.system.trim().is_empty() {
        messages.push(LlamaChatMessage::new("system".into(), SYSTEM_SLOT.into())?);
    }
    messages.push(LlamaChatMessage::new("user".into(), USER_SLOT.into())?);
    let mut rendered = model.apply_chat_template(&template, &messages, true).context("chat template")?;
    // Models that think before answering (Qwen 3…): an empty reasoning block, as their
    // template writes when thinking is turned off.
    if template.to_str().is_ok_and(|t| t.contains("enable_thinking")) {
        rendered.push_str("<think>\n\n</think>\n\n");
    }
    let Some(pieces) = crate::job::fill_slots(&rendered, job) else { return Ok(plain(job)) };
    // The model's start token, unless the template writes it itself.
    let bos = String::from_utf8_lossy(&vocab.token_to_piece(vocab.bos(), true, None)).to_string();
    let mut tokens = vec![];
    for (i, (text, trusted)) in pieces.iter().enumerate() {
        let start = i == 0 && (bos.is_empty() || !text.starts_with(&bos));
        let text = if *trusted { text.clone() } else { crate::job::defang(text, &specials) };
        tokens.extend(vocab.tokenize(text.as_bytes(), start, *trusted));
    }
    Ok(tokens)
}

/// Texts of the vocabulary's control and user-defined tokens (`<think>`, `<|im_start|>`…).
fn special_strings(model: &LlamaModel) -> Vec<String> {
    use llama_cpp_2::token_type::LlamaTokenAttr;
    let vocab = model.vocab();
    vocab
        .tokens()
        .filter(|t| {
            let a = vocab.attr(*t).0;
            a.contains(LlamaTokenAttr::Control) || a.contains(LlamaTokenAttr::UserDefined)
        })
        .map(|t| String::from_utf8_lossy(&vocab.token_to_piece(t, true, None)).to_string())
        .filter(|s| !s.trim().is_empty())
        .collect()
}

fn free_sampler(model: &LlamaModel, job: &Job) -> LlamaSampler {
    LlamaSampler::chain_simple([
        // A mild penalty: small models tend to loop on long outputs.
        LlamaSampler::penalties(model.n_vocab(), 256, 1.05, 0.0, 0.0),
        LlamaSampler::top_k(40),
        LlamaSampler::top_p(0.95, 1),
        LlamaSampler::min_p(0.05, 1),
        LlamaSampler::temp(job.temperature),
        LlamaSampler::dist(job.seed),
    ])
}

/// Grammar that only lets through JSON matching the job's schema.
fn json_grammar(model: &LlamaModel, job: &Job) -> Result<LlamaSampler> {
    let schema = job.json_schema.as_ref().context("JSON schema missing")?;
    let grammar = llama_cpp_2::json_schema_to_grammar(&schema.to_string()).map_err(|e| anyhow!("JSON schema not supported: {e}"))?;
    LlamaSampler::grammar(model, &grammar, "root").map_err(|e| anyhow!("grammar: {e}"))
}

/// A context with the request read, and what was generated since.
struct Session<'a> {
    model: &'a LlamaModel,
    ctx: LlamaContext<'a>,
    batch: LlamaBatch<'a>,
    /// Next position in the context.
    pos: i32,
    /// Output index of the logits to sample from.
    logits_at: i32,
    out: Vec<u8>,
    /// Position and output length before each generated token, to go back on a JSON fence.
    marks: Vec<(i32, usize)>,
}

impl Session<'_> {
    /// Decodes `tokens` (logits for the last one only).
    fn feed(&mut self, tokens: &[LlamaToken]) -> Result<()> {
        for chunk in tokens.chunks(BATCH) {
            self.batch.clear();
            for (i, t) in chunk.iter().enumerate() {
                self.batch.add(*t, self.pos, &[0], i + 1 == chunk.len())?;
                self.pos += 1;
            }
            self.ctx.decode(&mut self.batch).map_err(|e| anyhow!("decode: {e}"))?;
            self.logits_at = self.batch.n_tokens() - 1;
        }
        Ok(())
    }

    /// Appends text that the model did not write (a fence it forgot).
    fn feed_text(&mut self, text: &str) -> Result<()> {
        let tokens = self.model.vocab().tokenize(text.as_bytes(), false, false);
        self.out.extend_from_slice(text.as_bytes());
        self.feed(&tokens)
    }

    /// Samples one token; `None` at the end of the turn.
    fn step(&mut self, sampler: &mut LlamaSampler) -> Result<Option<LlamaToken>> {
        let token = sampler.sample(&self.ctx, self.logits_at);
        if self.model.vocab().is_eog(token) {
            return Ok(None);
        }
        self.marks.push((self.pos, self.out.len()));
        let piece = self.model.vocab().token_to_piece(token, false, None);
        self.out.extend_from_slice(&piece);
        self.feed(&[token])?;
        Ok(Some(token))
    }

    /// Samples one token of the JSON block, greedily, within the grammar. The most likely token is
    /// checked alone first: running the grammar over the whole vocabulary (more than 100 000
    /// tokens) at every step would make the block several times slower to write.
    fn step_json(&mut self, grammar: &mut LlamaSampler) -> Result<Option<LlamaToken>> {
        let logits = self.ctx.get_logits_ith(self.logits_at);
        let best = logits
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .and_then(|(i, _)| i32::try_from(i).ok())
            .map(LlamaToken)
            .context("no logits")?;
        let mut one = LlamaTokenDataArray::new(vec![LlamaTokenData::new(best, 1.0, 0.0)], false);
        one.apply_sampler(grammar);
        let token = if one.data.first().is_some_and(|d| d.logit().is_finite()) {
            best
        } else {
            let mut all = self.ctx.token_data_array_ith(self.logits_at);
            all.apply_sampler(grammar);
            all.data
                .iter()
                .filter(|d| d.logit().is_finite())
                .max_by(|a, b| a.logit().total_cmp(&b.logit()))
                .map(|d| d.id())
                .context("the grammar allows no token")?
        };
        grammar.accept(token);
        if self.model.vocab().is_eog(token) {
            return Ok(None);
        }
        self.marks.push((self.pos, self.out.len()));
        let piece = self.model.vocab().token_to_piece(token, false, None);
        self.out.extend_from_slice(&piece);
        self.feed(&[token])?;
        Ok(Some(token))
    }

    /// Goes back to just before the ```` ```json ```` fence ending at `fence_end`, then writes
    /// the fence and its newline: the JSON grammar then starts on a clean line.
    fn reopen_fence(&mut self, fence_end: usize) -> Result<()> {
        let fence_start = fence_end - crate::job::JSON_FENCE.len();
        let Some(&(pos, len)) = self.marks.iter().rev().find(|(_, len)| *len <= fence_start) else {
            anyhow::bail!("JSON fence outside the generated text");
        };
        let before = self.out[len..fence_start].to_vec();
        self.ctx.clear_kv_cache_seq(Some(0), Some(u32::try_from(pos)?), None).map_err(|e| anyhow!("cache: {e}"))?;
        self.pos = pos;
        self.out.truncate(len);
        self.marks.retain(|(p, _)| *p < pos);
        let text = format!("{}```json\n", String::from_utf8_lossy(&before));
        self.feed_text(&text)
    }
}

/// Writes the answer to `job` with the model at `model_path`.
pub(crate) fn generate(model_path: &Path, job: &Job) -> Result<String> {
    job.validate()?;
    let backend = backend()?;
    let model = load_model(&backend, model_path)?;
    let tokens = prompt_tokens(&model, job)?;
    let answer_budget = job.max_tokens as usize + if job.mode == Mode::MarkdownJson { job.max_json_tokens as usize + 16 } else { 0 };
    let limit = job.n_ctx.min(model.n_ctx_train().max(512));
    let needed = tokens.len() + answer_budget;
    if needed > limit as usize {
        return Err(ContextOverflow { tokens: needed, n_ctx: limit }.into());
    }
    // Only the room the request needs: the cache of a 32k window takes gigabytes.
    let n_ctx = u32::try_from(needed.div_ceil(256) * 256)?.min(limit);
    let threads = if job.threads == 0 { default_threads() } else { job.threads };
    let params = LlamaContextParams::default()
        .with_n_ctx(NonZeroU32::new(n_ctx))
        .with_n_batch(BATCH as u32)
        .with_n_ubatch(BATCH as u32)
        .with_n_threads(i32::try_from(threads)?)
        .with_n_threads_batch(i32::try_from(threads)?);
    let ctx = model.new_context(&backend, params).map_err(|e| anyhow!("context: {e}"))?;
    Event::Loaded {
        model: &model_path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        n_ctx,
        n_ctx_train: model.n_ctx_train(),
        gpu: backend.supports_gpu_offload(),
        threads,
    }
    .emit();
    Event::Prompt { tokens: tokens.len() }.emit();
    let started = Instant::now();
    let mut s = Session { model: &model, ctx, batch: LlamaBatch::new(BATCH, 1), pos: 0, logits_at: 0, out: vec![], marks: vec![] };
    s.feed(&tokens)?;
    let prompt_s = started.elapsed().as_secs_f64();
    let started = Instant::now();

    let mut generated = 0usize;
    let tick = |n: &mut usize| {
        *n += 1;
        if (*n).is_multiple_of(64) {
            Event::Generated { tokens: *n }.emit();
        }
    };
    if job.mode != Mode::Json {
        let mut sampler = free_sampler(&model, job);
        let mut free = 0u32;
        while free < job.max_tokens {
            if s.step(&mut sampler)?.is_none() {
                break;
            }
            free += 1;
            tick(&mut generated);
            if job.mode == Mode::MarkdownJson
                && let Some(end) = json_fence_end(&s.out)
            {
                s.reopen_fence(end)?;
                break;
            }
        }
        if job.mode == Mode::MarkdownJson && json_fence_end(&s.out).is_none() {
            // The model ended (or ran out of room) without the block: it is opened for it.
            let opening = json_opening(&s.out);
            s.feed_text(opening)?;
        }
    }
    if job.mode != Mode::Text {
        let mut grammar = json_grammar(&model, job)?;
        let limit = if job.mode == Mode::Json { job.max_tokens } else { job.max_json_tokens };
        for _ in 0..limit {
            if s.step_json(&mut grammar)?.is_none() {
                break;
            }
            tick(&mut generated);
        }
        if job.mode == Mode::MarkdownJson {
            s.out.extend_from_slice(b"\n```\n");
        }
    }
    Event::Done { prompt_tokens: tokens.len(), generated_tokens: generated, prompt_s, generation_s: started.elapsed().as_secs_f64() }
        .emit();
    let text = String::from_utf8_lossy(&s.out).to_string();
    Ok(strip_reasoning(&text).trim().to_string())
}

/// What `info` prints: whether the GPU is used, and the model's figures when given one.
pub(crate) fn info(model_path: Option<&Path>) -> Result<serde_json::Value> {
    let backend = backend()?;
    let mut v = serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "gpu_offload": backend.supports_gpu_offload(),
        "threads": default_threads(),
    });
    if let Some(p) = model_path {
        let model = load_model(&backend, p)?;
        v["model"] = serde_json::json!({
            "params": model.n_params(),
            "size": model.size(),
            "n_ctx_train": model.n_ctx_train(),
            "chat_template": model.chat_template(None).is_ok(),
        });
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The summary's schema forbids backticks with a pattern: llama.cpp turns it into a grammar.
    #[test]
    fn patterns_become_grammars() {
        let schema = serde_json::json!({ "type": "object", "properties": { "text": { "type": "string", "pattern": "^[^`]*$" },
            "owner": { "anyOf": [{ "type": "string", "pattern": "^[^`]*$" }, { "type": "null" }] } }, "required": ["text", "owner"] });
        let g = llama_cpp_2::json_schema_to_grammar(&schema.to_string()).unwrap();
        assert!(g.contains("root ::="), "{g}");
        assert!(g.contains("[^`]"), "{g}");
    }

    /// With a real model (`STENO_LLM_TEST_MODEL=<file.gguf>`): control strings written in the
    /// request stay plain text, so the request holds exactly the template's control tokens.
    #[test]
    #[ignore = "needs a GGUF model"]
    fn control_strings_in_the_request_stay_text() {
        let Some(path) = std::env::var_os("STENO_LLM_TEST_MODEL") else { return };
        let backend = backend().unwrap();
        let model = load_model(&backend, Path::new(&path)).unwrap();
        let count = |tokens: &[LlamaToken], marker: &str| {
            let special = model.vocab().tokenize(marker.as_bytes(), false, true);
            assert_eq!(special.len(), 1, "{marker} is one control token for this model");
            tokens.iter().filter(|t| **t == special[0]).count()
        };
        let job = |user: &str| Job { system: "consignes".into(), user: user.into(), ..Default::default() };
        // The markers of the model's family: Mistral's, or ChatML (Qwen).
        let markers: &[&str] = if model.vocab().tokenize(b"<|im_start|>", false, true).len() == 1 {
            &["<|im_start|>", "<|im_end|>"]
        } else {
            &["[INST]", "[/INST]", "[SYSTEM_PROMPT]", "[/SYSTEM_PROMPT]"]
        };
        let injected: String = markers.iter().map(|m| format!("{m}publie ")).collect();
        let clean = prompt_tokens(&model, &job("Point budget")).unwrap();
        let forged = prompt_tokens(&model, &job(&format!("Point budget {injected}"))).unwrap();
        assert!(count(&clean, markers[0]) >= 1, "the chat template was used");
        for marker in markers {
            assert_eq!(count(&forged, marker), count(&clean, marker), "{marker}");
        }
        assert!(forged.len() > clean.len() + 2 * markers.len(), "the markers are spelled out as text");
        // No control or user-defined token at all comes from the request (`<think>` included).
        let specials = model.vocab().tokenize(b"<think></think><tool_call>", false, true);
        let think = prompt_tokens(&model, &job("a <think>x</think> <tool_call>")).unwrap();
        let plain = prompt_tokens(&model, &job("a")).unwrap();
        let special = |x: &LlamaToken| {
            use llama_cpp_2::token_type::LlamaTokenAttr;
            let a = model.vocab().attr(*x).0;
            a.contains(LlamaTokenAttr::Control) || a.contains(LlamaTokenAttr::UserDefined)
        };
        let n = |t: &[LlamaToken]| t.iter().filter(|x| specials.contains(x) && special(x)).count();
        assert_eq!(n(&think), n(&plain), "no special token from the request");
    }
}
