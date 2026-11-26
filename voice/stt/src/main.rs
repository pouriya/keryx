//! Command-line entry point for Keryx speech recognition.

use anyhow::{Context, Result, ensure};
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde_json::json;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;
use taraneh_stt::{
    Audio, AudioStream, DeviceChoice, Engine, Language, TranscribeOptions, Transcript,
};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Transcribe a complete Ogg Opus or WAV recording.
    File {
        #[command(flatten)]
        options: Options,
        #[arg(long)]
        input: PathBuf,
    },
    /// Read mono S16LE PCM from stdin and emit finalized segments as JSON lines.
    Stream {
        #[command(flatten)]
        options: Options,
        #[arg(long)]
        sample_rate: u32,
    },
    /// Print the CLI protocol version and available sources as JSON.
    Capabilities,
    /// Time model loading and transcription of one embedded second of speech.
    Measure {
        #[command(flatten)]
        options: Options,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Source {
    Taraneh,
}

#[derive(Args)]
struct Options {
    #[arg(long)]
    source: Source,
    #[arg(long)]
    model: PathBuf,
    #[arg(long, value_enum, default_value = "fa")]
    language: Language,
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=256))]
    threads: u32,
}

impl Options {
    fn load(&self) -> Result<Engine> {
        match self.source {
            Source::Taraneh => Engine::load(&self.model, DeviceChoice::Auto)
                .context("cannot initialize the Taraneh model"),
        }
    }

    fn recognize(&self, audio: &Audio) -> Result<Transcript> {
        self.load()?.transcribe_pcm(
            &audio.samples,
            TranscribeOptions {
                language: self.language,
                threads: self.threads as usize,
                ..TranscribeOptions::default()
            },
            &AtomicBool::new(false),
        )
    }
}

fn recognize_file(options: &Options, input: &Path) -> Result<()> {
    let mut file = BufReader::new(File::open(input).context("cannot open input audio")?);
    let audio = if file.fill_buf()?.starts_with(b"OggS") {
        Audio {
            samples: keryx_voice_audio::decode(file).context("cannot decode Ogg Opus input")?,
        }
    } else {
        Audio::from_wav_reader(file).context("cannot decode WAV input")?
    };
    let transcript = options.recognize(&audio)?;
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, &transcript)?;
    writeln!(stdout)?;
    Ok(())
}

fn recognize_stream(options: &Options, sample_rate: u32) -> Result<()> {
    let mut stream = AudioStream::new(sample_rate, TranscribeOptions::default().vad)?;
    let engine = options.load()?;
    let stop = AtomicBool::new(false);
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut bytes = [0; 8_192];
    let mut carry = 0;
    let mut samples = Vec::with_capacity(bytes.len() / 2);
    loop {
        let n = input.read(&mut bytes[carry..])?;
        if n == 0 {
            ensure!(carry == 0, "input ended in an incomplete PCM sample");
            stream.finish()?;
        } else {
            let len = carry + n;
            let frames = bytes[..len].chunks_exact(2);
            samples.clear();
            samples.extend(
                frames
                    .clone()
                    .map(|sample| f32::from(i16::from_le_bytes([sample[0], sample[1]])) / 32_768.0),
            );
            carry = len % 2;
            if carry != 0 {
                bytes[0] = bytes[len - 1];
            }
            stream.push(&samples)?;
        }
        engine.transcribe_stream(
            &mut stream,
            options.language,
            options.threads as usize,
            &stop,
            |segment| {
                serde_json::to_writer(&mut output, &segment)?;
                writeln!(output)?;
                output.flush()?;
                Ok(())
            },
        )?;
        if n == 0 {
            return Ok(());
        }
    }
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::File { options, input } => recognize_file(&options, &input),
        Command::Stream {
            options,
            sample_rate,
        } => recognize_stream(&options, sample_rate),
        Command::Capabilities => {
            println!(
                "{}",
                json!({
                    "version": 1,
                    "sources": {
                        "taraneh": { "model_files": ["."], "languages": ["fa", "en"] }
                    }
                })
            );
            Ok(())
        }
        Command::Measure { options } => {
            let start = Instant::now();
            let audio = Audio::from_wav_reader(Cursor::new(include_bytes!("measure.wav")))?;
            let transcript = options.recognize(&audio)?;
            ensure!(
                !transcript.text.trim().is_empty() && !transcript.segments.is_empty(),
                "benchmark audio produced no transcript"
            );
            println!("{}", json!({"elapsed_ms": start.elapsed().as_millis()}));
            Ok(())
        }
    }
}
