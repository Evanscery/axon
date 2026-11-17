//! The engine: llama.cpp, in this process, on the CPU.
//!
//! A loaded model lives on a thread of its own, which owns the model and its context
//! (llama.cpp's context must stay on one thread) and ends when the model is dropped.
//! What the context has already read is remembered: the next request re-reads only
//! what differs from the last one, which in a conversation is the newest turn.

use crate::engine::{Engine, Load, Loaded};
use crate::shape;
use axon_contracts::local::{Chat, Choose, Chosen, Reply};
use axon_contracts::models::{Message, Role, Stop};
use axon_contracts::Usage;
use llama_cpp_4::prelude::*;
// The prelude brings llama-cpp-4's own `Result<T>`; this file means the standard one.
use std::result::Result;
use std::num::NonZeroU32;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Tokens read in one step.
const STEP: usize = 512;

pub struct Llama;

/// llama.cpp is set up once per process. Its own log lines go nowhere unless
/// `AXON_LLAMA_LOG` is set.
fn backend() -> Result<&'static LlamaBackend, String> {
    static BACKEND: OnceLock<Result<LlamaBackend, String>> = OnceLock::new();
    BACKEND
        .get_or_init(|| {
            let mut backend = LlamaBackend::init().map_err(|e| e.to_string())?;
            if std::env::var_os("AXON_LLAMA_LOG").is_none() {
                backend.void_logs();
            }
            tracing::info!("models-local: llama.cpp {}", llama_cpp_4::print_system_info().trim());
            Ok(backend)
        })
        .as_ref()
        .map_err(Clone::clone)
}

enum Job {
    Chat { req: Chat, limit: u32, events: Sender<Event>, stop: Arc<AtomicBool> },
    Choose { req: Choose, done: Sender<Result<Chosen, String>> },
}

enum Event {
    Said(String),
    Done(Result<Reply, String>),
}

struct Handle {
    jobs: Sender<Job>,
}

/// What the engine was compiled to need from the processor (see the build setup:
/// tools/ndk-shim on Android). Asked before a model is loaded: on a processor without
/// it the app would be killed, not given an error.
fn processor() -> Result<(), String> {
    #[cfg(all(target_os = "android", target_arch = "aarch64"))]
    if !std::arch::is_aarch64_feature_detected!("dotprod") {
        return Err("this phone's processor is too old to run models on it".into());
    }
    Ok(())
}

impl Engine for Llama {
    fn load(&self, file: &Path, load: &Load) -> Result<Arc<dyn Loaded>, String> {
        processor()?;
        let (jobs, inbox) = channel::<Job>();
        let (ready, loaded) = channel::<Result<(), String>>();
        let (file, window, threads) = (file.to_path_buf(), load.window, load.threads);
        std::thread::Builder::new()
            .name("axon-llama".into())
            .spawn(move || run(file, window, threads, ready, inbox))
            .map_err(|e| e.to_string())?;
        loaded.recv().map_err(|_| "the model's thread ended while loading".to_string())??;
        Ok(Arc::new(Handle { jobs }))
    }
}

impl Loaded for Handle {
    fn chat(&self, req: &Chat, limit: u32, said: &mut dyn FnMut(&str), stop: &AtomicBool) -> Result<Reply, String> {
        let (events, inbox) = channel();
        let halt = Arc::new(AtomicBool::new(false));
        let gone = || "the model's thread ended".to_string();
        self.jobs.send(Job::Chat { req: req.clone(), limit, events, stop: halt.clone() }).map_err(|_| gone())?;
        loop {
            match inbox.recv_timeout(Duration::from_millis(50)) {
                Ok(Event::Said(text)) => said(&text),
                Ok(Event::Done(reply)) => return reply,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(gone()),
            }
            if stop.load(Ordering::Relaxed) {
                halt.store(true, Ordering::Relaxed);
            }
        }
    }

    fn choose(&self, req: &Choose) -> Result<Chosen, String> {
        let (done, answer) = channel();
        let gone = || "the model's thread ended".to_string();
        self.jobs.send(Job::Choose { req: req.clone(), done }).map_err(|_| gone())?;
        answer.recv().map_err(|_| gone())?
    }
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn run(file: PathBuf, window: u32, threads: u32, ready: Sender<Result<(), String>>, inbox: Receiver<Job>) {
    let backend = match backend() {
        Ok(backend) => backend,
        Err(e) => return drop(ready.send(Err(e))),
    };
    if !file.is_file() {
        return drop(ready.send(Err(format!("{} does not exist", file.display()))));
    }
    let model = match LlamaModel::load_from_file(backend, &file, &LlamaModelParams::default().with_n_gpu_layers(0)) {
        Ok(model) => model,
        Err(e) => return drop(ready.send(Err(text(e)))),
    };
    // Never more than the model was trained to read.
    let window = window.min(model.n_ctx_train().max(64));
    let threads = i32::try_from(threads.max(1)).unwrap_or(1);
    let params = LlamaContextParams::default()
        .with_n_ctx(NonZeroU32::new(window))
        .with_n_batch(STEP as u32)
        .with_n_threads(threads)
        .with_n_threads_batch(threads);
    let ctx = match model.new_context(backend, params) {
        Ok(ctx) => ctx,
        Err(e) => return drop(ready.send(Err(text(e)))),
    };
    let templates = match ChatTemplates::from_model(&model, None) {
        Ok(templates) => templates,
        Err(e) => return drop(ready.send(Err(format!("no chat template: {e}")))),
    };
    // A model with a recurrent state (Qwen3.5's linear attention) cannot go back to an
    // earlier point of what it read; it starts again from a saved state instead.
    let rewinds = !(model.is_recurrent() || model.is_hybrid());
    let mut session =
        Session { model: &model, ctx, templates, read: Vec::new(), batch: LlamaBatch::new(STEP, 1), rewinds, mark: None };
    if ready.send(Ok(())).is_err() {
        return;
    }
    // Ends when the handle is dropped: the context goes, then the model.
    for job in inbox {
        match job {
            Job::Chat { req, limit, events, stop } => {
                let mut said = |text: &str| drop(events.send(Event::Said(text.to_string())));
                let reply = catch_unwind(AssertUnwindSafe(|| session.chat(&req, limit, &mut said, &stop)))
                    .unwrap_or_else(|_| Err(session.broke()));
                let _ = events.send(Event::Done(reply));
            }
            Job::Choose { req, done } => {
                let chosen =
                    catch_unwind(AssertUnwindSafe(|| session.choose(&req))).unwrap_or_else(|_| Err(session.broke()));
                let _ = done.send(chosen);
            }
        }
    }
}

struct Session<'m> {
    model: &'m LlamaModel,
    ctx: LlamaContext<'m>,
    templates: ChatTemplates,
    /// The tokens the context holds, in order.
    read: Vec<LlamaToken>,
    batch: LlamaBatch,
    /// Whether the context can drop what it read after a point.
    rewinds: bool,
    /// For a context that cannot: its state at the end of the last conversation read,
    /// before the turn the model was to write. The next request of that conversation
    /// starts with these tokens and goes on from there.
    mark: Option<Mark>,
}

struct Mark {
    tokens: Vec<LlamaToken>,
    state: Vec<u8>,
}

impl Session<'_> {
    fn forget(&mut self) {
        self.ctx.clear_kv_cache();
        self.read.clear();
        self.mark = None;
    }

    /// Goes back to the saved state when `tokens` go on from it. How many tokens the
    /// context then holds.
    fn back_to_mark(&mut self, tokens: &[LlamaToken]) -> usize {
        self.ctx.clear_kv_cache();
        self.read.clear();
        let Some(mark) = &self.mark else { return 0 };
        if mark.tokens.len() >= tokens.len() || !tokens.starts_with(&mark.tokens) {
            return 0;
        }
        if self.ctx.state_seq_set_data(&mark.state, 0) == 0 {
            self.ctx.clear_kv_cache();
            self.mark = None;
            return 0;
        }
        self.read = mark.tokens.clone();
        self.read.len()
    }

    fn save_mark(&mut self) {
        let mut state = vec![0u8; self.ctx.state_seq_get_size(0)];
        let written = self.ctx.state_seq_get_data(&mut state, 0);
        state.truncate(written);
        self.mark = (written > 0).then(|| Mark { tokens: self.read.clone(), state });
    }

    fn broke(&mut self) -> String {
        self.forget();
        "llama.cpp gave up on this request".into()
    }

    /// The request as the model's own prompt, in tokens, with what llama.cpp knows
    /// about reading the answer back.
    ///
    /// Also where the conversation itself ends, before the start of the turn the model is
    /// to write: a context that cannot go back saves its state there (0: it need not).
    fn prompt(&self, messages: &[Message], tools: Option<String>) -> Result<(ChatParams, Vec<LlamaToken>, usize), String> {
        let params = |turn: bool| {
            // Small models answer worse, not better, when they first think aloud; and a
            // phone should not spend a minute on it.
            let mut params = ChatApplyParams::new(shape::messages(messages))
                .with_enable_thinking(false)
                .with_add_generation_prompt(turn)
                // The tokenizer adds these itself: the template must not add them again.
                .with_add_bos_eos(self.model.add_bos_token(), self.model.add_eos_token());
            if let Some(tools) = &tools {
                params = params.with_tools(tools.clone()).with_parallel_tool_calls(true);
            }
            params
        };
        let applied = self.templates.apply(&params(true)).map_err(text)?;
        let tokens = applied.tokenize_prompt(self.model, AddBos::Always).map_err(text)?;
        let settled = match self.rewinds {
            true => 0,
            false => {
                let without = self.templates.apply(&params(false)).map_err(text)?;
                let without = without.tokenize_prompt(self.model, AddBos::Always).map_err(text)?;
                without.iter().zip(&tokens).take_while(|(a, b)| a == b).count()
            }
        };
        let window = self.ctx.n_ctx() as usize;
        if tokens.is_empty() {
            return Err("the request is empty".into());
        }
        if tokens.len() >= window {
            return Err(format!("the conversation is {} tokens, more than the {window} this model is run with", tokens.len()));
        }
        Ok((applied, tokens, settled))
    }

    /// Makes the context hold exactly `tokens`. Returns how many it already held, and
    /// where in the last step the scores for the next token are.
    /// `settled`: where to save the state for the next request, when the context cannot
    /// go back (see [`Session::prompt`]).
    fn feed(&mut self, tokens: &[LlamaToken], settled: usize) -> Result<(usize, i32), String> {
        let mut same = self.read.iter().zip(tokens).take_while(|(a, b)| a == b).count();
        // The last token is always read again: its scores are what comes next.
        same = same.min(tokens.len() - 1);
        if same < self.read.len() {
            let from = u32::try_from(same).map_err(text)?;
            if self.rewinds && self.ctx.clear_kv_cache_seq(Some(0), Some(from), None).unwrap_or(false) {
                self.read.truncate(same);
            } else {
                same = self.back_to_mark(tokens);
            }
        }
        let settled = if self.rewinds || settled >= tokens.len() { 0 } else { settled };
        let mut at = 0;
        while self.read.len() < tokens.len() {
            let from = self.read.len();
            let mut end = tokens.len().min(from + STEP);
            if from < settled && settled < end {
                end = settled;
            }
            let step = &tokens[from..end];
            self.batch.clear();
            for (i, token) in step.iter().enumerate() {
                let position = i32::try_from(from + i).map_err(text)?;
                self.batch.add(*token, position, &[0], from + i + 1 == tokens.len()).map_err(text)?;
            }
            if let Err(e) = self.ctx.decode(&mut self.batch) {
                self.forget();
                return Err(text(e));
            }
            at = self.batch.n_tokens() - 1;
            self.read.extend_from_slice(step);
            if settled > 0 && self.read.len() == settled {
                self.save_mark();
            }
        }
        Ok((same, at))
    }

    fn chat(&mut self, req: &Chat, limit: u32, said: &mut dyn FnMut(&str), stop: &AtomicBool) -> Result<Reply, String> {
        let tools = (!req.tools.is_empty()).then(|| shape::tools(&req.tools));
        let (applied, prompt, settled) = self.prompt(&req.messages, tools)?;
        let (reused, mut at) = self.feed(&prompt, settled)?;
        let limit = (limit as usize).min(self.ctx.n_ctx() as usize - prompt.len());

        // The grammar first: it rules out what would not be a well-formed tool call,
        // and stays out of the way until the model starts one.
        let mut chain: Vec<LlamaSampler> = applied.grammar_sampler(self.model).into_iter().collect();
        match req.temperature {
            Some(t) if t <= 0.0 => chain.push(LlamaSampler::greedy()),
            t => chain.extend([
                LlamaSampler::top_k(40),
                LlamaSampler::top_p(0.95, 1),
                LlamaSampler::temp(t.unwrap_or(0.7)),
                LlamaSampler::dist(u32::MAX),
            ]),
        }
        let sampler = LlamaSampler::chain_simple(chain);
        let stops: Vec<String> = serde_json::from_str(&applied.additional_stops_json).unwrap_or_default();
        let mut pieces = StreamDetokenizer::new(self.model, Special::Tokenize);
        let (mut wrote, mut shown, mut written, mut ended) = (String::new(), String::new(), 0usize, Stop::MaxTokens);

        while written < limit {
            if stop.load(Ordering::Relaxed) {
                return Err("nobody is waiting for the answer".into());
            }
            let token = sampler.try_sample(&self.ctx, at).map_err(text)?;
            if self.model.is_eog_token(token) {
                ended = Stop::End;
                break;
            }
            written += 1;
            self.batch.clear();
            let position = i32::try_from(self.read.len()).map_err(text)?;
            self.batch.add(token, position, &[0], true).map_err(text)?;
            if let Err(e) = self.ctx.decode(&mut self.batch) {
                self.forget();
                return Err(text(e));
            }
            self.read.push(token);
            at = 0;

            // Half a character, or bytes that are no text at all: nothing to show yet.
            let piece = pieces.push(token).unwrap_or_default();
            if piece.is_empty() {
                continue;
            }
            wrote.push_str(&piece);
            let cut = stops.iter().filter(|s| !s.is_empty()).filter_map(|s| wrote.find(s.as_str())).min();
            if let Some(cut) = cut {
                wrote.truncate(cut);
                ended = Stop::End;
            }
            // What is shown is the answer's text only: not the model's markup around a
            // tool call, not its thinking.
            if let Ok((content, _)) = applied.parse(&wrote, true).map_err(text).and_then(|p| shape::read(&p, false)) {
                if content.len() > shown.len() && content.starts_with(&shown) {
                    said(&content[shown.len()..]);
                    shown = content;
                }
            }
            if cut.is_some() {
                break;
            }
        }

        let whole = ended == Stop::End;
        let parsed = match applied.parse(&wrote, !whole) {
            Ok(parsed) => parsed,
            // Not what the template's parser expects: still an answer, in the model's words.
            Err(_) => applied.parse(&wrote, true).unwrap_or_else(|_| serde_json::json!({ "content": wrote }).to_string()),
        };
        let (content, calls) = shape::read(&parsed, whole)?;
        if content.len() > shown.len() && content.starts_with(&shown) {
            said(&content[shown.len()..]);
        }
        Ok(Reply {
            stop: if calls.is_empty() { ended } else { Stop::ToolCalls },
            message: Message { role: Role::Assistant, content, tool_calls: calls, tool_call_id: None },
            usage: Usage { input: prompt.len() as u64, output: written as u64, cached: reused as u64 },
        })
    }

    fn choose(&mut self, req: &Choose) -> Result<Chosen, String> {
        let (_, prompt, settled) = self.prompt(&req.messages, None)?;
        let (reused, at) = self.feed(&prompt, settled)?;
        let mut firsts = Vec::new();
        for option in &req.options {
            let tokens = self.model.str_to_token(option, AddBos::Never).map_err(text)?;
            let first = *tokens.first().ok_or_else(|| format!("option {option:?} is empty"))?;
            if firsts.contains(&first) {
                return Err(format!("option {option:?} starts like another option"));
            }
            firsts.push(first);
        }
        let scores = self.ctx.get_logits_ith(at);
        let mut picked = Vec::new();
        for first in &firsts {
            let score = usize::try_from(first.0).ok().and_then(|i| scores.get(i)).ok_or("an option is outside the vocabulary")?;
            picked.push(*score);
        }
        Ok(Chosen {
            probabilities: req.options.iter().cloned().zip(shape::shares(&picked)).collect(),
            usage: Usage { input: prompt.len() as u64, output: 0, cached: reused as u64 },
        })
    }
}
