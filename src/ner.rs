//! GLiNER span-mode NER with a Japanese morphological word splitter (lindera / IPADIC).
//!
//! gline-rs ships a whitespace/regex splitter that treats a whole kana/kanji run as one
//! word, so names inside Japanese sentences cannot be isolated. The Japanese PII model
//! (DataSign/gliner-ja-pii-v1) was trained with a Janome (IPADIC) splitter that drops
//! whitespace-only tokens, so we rebuild the span pipeline with an equivalent splitter.

use std::borrow::Cow;
use std::collections::HashSet;
use std::path::Path;

use ::composable::*;
use gliner::model::pipeline::context::EntityContext;
use gliner::model::{input, output, params::Parameters};
use gliner::text::splitter::Splitter;
use gliner::text::token::Token;
use gliner::text::tokenizer::HFTokenizer;
use lindera::dictionary::load_dictionary;
use lindera::mode::Mode;
use lindera::segmenter::Segmenter;
use orp::model::Model;
use orp::params::RuntimeParameters;
use orp::pipeline::*;

use crate::Finding;

/// Words per inference chunk. Model max_len is 160 words incl. the label prompt.
const CHUNK_WORDS: usize = 120;
const CHUNK_OVERLAP: usize = 20;
const BATCH: usize = 8;

#[derive(Clone)]
pub struct JaSplitter {
    seg: Segmenter,
}

const HONORIFICS: &[&str] = &[
    "さん", "さま", "様", "氏", "くん", "君", "ちゃん", "殿", "先生", "部長", "課長", "係長", "社長", "専務", "常務",
    "会長", "主任", "室長", "所長", "店長",
];

impl JaSplitter {
    /// Dictionary rule (no model): IPADIC `名詞,固有名詞,人名` tokens directly followed by an
    /// honorific, plus adjacent 人名 tokens (姓+名). Catches surname-only mentions like 田中さん.
    pub fn honorific_persons(&self, text: &str) -> Vec<Finding> {
        let Ok(mut toks) = self.seg.segment(Cow::Borrowed(text)) else { return Vec::new() };
        let info: Vec<(usize, usize, bool, String)> = toks
            .iter_mut()
            .map(|t| {
                let d = t.details();
                let person = d.get(1) == Some(&"固有名詞") && d.get(2) == Some(&"人名");
                (t.byte_start, t.byte_end, person, t.surface.to_string())
            })
            .collect();
        let mut out = Vec::new();
        let mut i = 0;
        while i < info.len() {
            if !info[i].2 {
                i += 1;
                continue;
            }
            let mut j = i;
            while j + 1 < info.len() && info[j + 1].2 && info[j + 1].0 == info[j].1 {
                j += 1;
            }
            let honorific = info
                .get(j + 1)
                .is_some_and(|n| n.0 == info[j].1 && HONORIFICS.iter().any(|h| n.3.starts_with(h)));
            if honorific {
                out.push(Finding { start: info[i].0, end: info[j].1, kind: "PERSON".into(), source: "dict", score: 1.0 });
            }
            i = j + 1;
        }
        out
    }

    pub fn new() -> anyhow::Result<Self> {
        let dict = load_dictionary("embedded://ipadic")?;
        Ok(Self { seg: Segmenter::new(Mode::Normal, dict, None) })
    }

    /// (byte_start, byte_end) of non-whitespace morphemes.
    pub fn words(&self, text: &str) -> Vec<(usize, usize)> {
        match self.seg.segment(Cow::Borrowed(text)) {
            Ok(toks) => toks
                .iter()
                .filter(|t| !t.surface.trim().is_empty())
                .map(|t| (t.byte_start, t.byte_end))
                .collect(),
            Err(_) => Vec::new(),
        }
    }
}

impl Splitter for JaSplitter {
    fn split(&self, input: &str, limit: Option<usize>) -> gliner::util::result::Result<Vec<Token>> {
        let mut out = Vec::new();
        for (s, e) in self.words(input) {
            out.push(Token::new(s, e, &input[s..e]));
            if limit.is_some_and(|l| out.len() >= l) {
                break;
            }
        }
        Ok(out)
    }
}

/// Same composition as gline-rs `SpanPipeline`, but with our splitter.
pub struct JaSpanPipeline {
    splitter: JaSplitter,
    tokenizer: HFTokenizer,
    expected_inputs: HashSet<&'static str>,
    expected_outputs: HashSet<&'static str>,
}

impl<'a> Pipeline<'a> for JaSpanPipeline {
    type Input = input::text::TextInput;
    type Output = output::decoded::SpanOutput;
    type Context = EntityContext;
    type Parameters = Parameters;

    fn pre_processor(&self, params: &Self::Parameters) -> impl PreProcessor<'a, Self::Input, Self::Context> {
        composed![
            input::tokenized::RawToTokenized::new(&self.splitter, params.max_length),
            input::prompt::TokenizedToPrompt::default(),
            input::encoded::PromptsToEncoded::new(&self.tokenizer),
            input::tensors::span::EncodedToTensors::new(params.max_width),
            input::tensors::span::TensorsToSessionInput::default()
        ]
    }

    fn post_processor(&self, params: &Self::Parameters) -> impl PostProcessor<'a, Self::Output, Self::Context> {
        composed![
            output::tensors::SessionOutputToTensors::default(),
            output::decoded::span::TensorsToDecoded::new(params.threshold, params.max_width),
            output::decoded::sort::SpanSort::default(),
            output::decoded::greedy::GreedySearch::new(params.flat_ner, params.dup_label, params.multi_label)
        ]
    }

    fn expected_inputs(&self, _params: &Self::Parameters) -> Option<impl Iterator<Item = &str>> {
        Some(self.expected_inputs.iter().copied())
    }

    fn expected_outputs(&self, _params: &Self::Parameters) -> Option<impl Iterator<Item = &str>> {
        Some(self.expected_outputs.iter().copied())
    }
}

pub struct Ner {
    model: Model,
    pipeline: JaSpanPipeline,
    params: Parameters,
    labels: Vec<String>,
}

/// GLiNER label -> placeholder kind.
pub fn kind_for_label(label: &str) -> &'static str {
    match label {
        "person name" => "PERSON",
        "address" => "ADDRESS",
        "phone number" => "PHONE",
        "email address" => "EMAIL",
        "account number" => "ACCOUNT",
        "secret" => "SECRET",
        "date" => "DATE",
        "url" => "URL",
        _ => "PII",
    }
}

/// Product/tech names the model tends to tag as people.
const NOT_PEOPLE: &[&str] = &[
    "claude", "anthropic", "opus", "sonnet", "haiku", "fable", "gemini", "chatgpt", "copilot", "siri", "alexa",
    "luhn", "github", "gitlab", "docker", "linux", "windows", "android", "apple", "google", "amazon",
];

/// Shape check per kind: the model also fires on label words ("phone", "address") and jargon.
fn plausible(kind: &str, text: &str, start: usize, end: usize) -> bool {
    let s = &text[start..end];
    let digits = s.chars().filter(|c| c.is_numeric()).count();
    let ascii_alpha = s.chars().all(|c| c.is_ascii_alphabetic() || c == ' ' || c == '.' || c == '-' || c == '\'');
    match kind {
        "PHONE" => digits >= 7,
        "ACCOUNT" => digits >= 6,
        // Single capitalized English word (Magisk, Termux, Shizuku) is usually a tool name.
        // Accept it only with a title before or an honorific after; multi-word names pass.
        "PERSON" if ascii_alpha && !s.trim().contains(' ') => {
            let before = text[..start].trim_end().to_lowercase();
            let after = text[end..].trim_start();
            let titled = ["mr", "mr.", "ms", "ms.", "mrs", "mrs.", "dr", "dr.", "prof", "prof.", "mx", "mx."]
                .iter()
                .any(|t| before.ends_with(t) && before[..before.len() - t.len()].chars().last().is_none_or(|c| !c.is_alphanumeric()));
            let honorific = ["-san", "san", "さん", "様", "氏", "-sama", "sama"].iter().any(|h| after.starts_with(h));
            (titled || honorific) && !NOT_PEOPLE.iter().any(|w| s.to_lowercase() == *w)
        }
        "EMAIL" => s.contains('@'),
        "ADDRESS" => digits > 0 || s.chars().any(|c| "都道府県市区町村郡丁目番地号".contains(c)),
        "PERSON" => {
            let lower = s.to_lowercase();
            !(ascii_alpha && s == lower) // all-lowercase English -> common word, not a name
                && !(s.len() <= 4 && s.chars().all(|c| c.is_ascii_uppercase())) // acronym
                && !NOT_PEOPLE.iter().any(|w| lower == *w)
        }
        _ => true,
    }
}

impl Ner {
    pub fn load(dir: &Path, splitter: JaSplitter, threshold: f32, labels: Vec<String>) -> anyhow::Result<Self> {
        let model_path = ["model_quantized.onnx", "model.onnx"]
            .iter()
            .map(|f| dir.join(f))
            .find(|p| p.exists())
            .ok_or_else(|| anyhow::anyhow!("no model(_quantized).onnx in {}", dir.display()))?;
        let tok_path = dir.join("tokenizer.json");
        let tokenizer = HFTokenizer::from_file(&tok_path)
            .map_err(|e| anyhow::anyhow!("tokenizer {}: {e}", tok_path.display()))?;
        let pipeline = JaSpanPipeline {
            splitter,
            tokenizer,
            expected_inputs: input::tensors::span::SpanTensors::inputs().into_iter().collect(),
            expected_outputs: output::decoded::span::TensorsToDecoded::outputs().into_iter().collect(),
        };
        let model = Model::new(&model_path, RuntimeParameters::default())
            .map_err(|e| anyhow::anyhow!("model {}: {e}", model_path.display()))?;
        let params = Parameters::default()
            .with_threshold(threshold)
            .with_max_width(25)
            .with_max_length(Some(160));
        Ok(Self { model, pipeline, params, labels })
    }

    pub fn detect(&self, text: &str) -> anyhow::Result<Vec<Finding>> {
        let words = self.pipeline.splitter.words(text);
        if words.is_empty() {
            return Ok(Vec::new());
        }
        // Overlapping word windows -> (byte offset, chunk text)
        let mut chunks: Vec<(usize, String)> = Vec::new();
        let mut i = 0;
        loop {
            let end = (i + CHUNK_WORDS).min(words.len());
            let (s, e) = (words[i].0, words[end - 1].1);
            chunks.push((s, text[s..e].to_string()));
            if end == words.len() {
                break;
            }
            i = end - CHUNK_OVERLAP;
        }

        let mut out = Vec::new();
        for batch in chunks.chunks(BATCH) {
            let texts: Vec<String> = batch.iter().map(|(_, t)| t.clone()).collect();
            let inp = input::text::TextInput::new(texts, self.labels.clone())
                .map_err(|e| anyhow::anyhow!("input: {e}"))?;
            let res = self
                .model
                .inference(inp, &self.pipeline, &self.params)
                .map_err(|e| anyhow::anyhow!("inference: {e}"))?;
            for spans in res.spans {
                for sp in spans {
                    let (off, _) = &batch[sp.sequence()];
                    let (s, e) = sp.offsets();
                    let mut start = off + s;
                    let mut e = e;
                    // keep honorifics visible: 鈴木部長 -> [PERSON_1]部長
                    if sp.class() == "person name" {
                        let t = &text[off + s..off + e];
                        if let Some(h) = HONORIFICS.iter().find(|h| t.ends_with(**h) && t.len() > h.len()) {
                            e -= h.len();
                        }
                    }
                    // splitter separates 〒 from the postal code; keep it inside the address
                    if sp.class() == "address" && text[..start].trim_end().ends_with('〒') {
                        start = text[..start].trim_end().len() - '〒'.len_utf8();
                    }
                    let kind = kind_for_label(sp.class());
                    if !plausible(kind, text, start, off + e) {
                        continue;
                    }
                    out.push(Finding {
                        start,
                        end: off + e,
                        kind: kind.to_string(),
                        source: "ner",
                        score: sp.probability(),
                    });
                }
            }
        }
        Ok(out)
    }
}
