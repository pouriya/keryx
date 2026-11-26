//! Command-line entry point for Keryx speech synthesis.

use anyhow::{Context, Result, ensure};
use cilla_tts::{DeviceChoice, Engine, MODEL_FILES, Voice, write_pcm16};
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde_json::json;
use std::fs::OpenOptions;
use std::io::{self, BufRead, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Read a complete UTF-8 text from stdin and write an Ogg Opus voice note.
    File {
        #[command(flatten)]
        options: Options,
        #[arg(long)]
        output: PathBuf,
    },
    /// Read one UTF-8 text chunk per line and emit 24 kHz mono S16LE PCM.
    Stream {
        #[command(flatten)]
        options: Options,
    },
    /// Print the CLI protocol version and available sources as JSON.
    Capabilities,
    /// Time model loading, synthesis of an embedded phrase and Opus encoding.
    Measure {
        #[command(flatten)]
        options: Options,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Source {
    Cilla,
}

#[derive(Args)]
struct Options {
    #[arg(long)]
    source: Source,
    #[arg(long)]
    model: PathBuf,
    #[arg(long, value_enum, default_value = "woman")]
    voice: Voice,
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=256))]
    threads: u32,
}

impl Options {
    fn load(&self) -> Result<Engine> {
        xn::set_num_threads(self.threads as usize);
        match self.source {
            Source::Cilla => Engine::load(&self.model, DeviceChoice::Auto)
                .context("cannot initialize the Cilla model"),
        }
    }
}

fn synthesize_file(options: &Options, output: &Path) -> Result<()> {
    let mut text = String::new();
    io::stdin().read_to_string(&mut text)?;
    let pcm = options.load()?.speak(options.voice, &text)?;
    let file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(output)
        .context("cannot create output file")?;
    if let Err(error) = keryx_voice_audio::encode(BufWriter::new(file), &pcm) {
        let _ = std::fs::remove_file(output);
        return Err(error).context("cannot write Ogg Opus output");
    }
    let (duration_ms, waveform) = keryx_voice_audio::preview(&pcm);
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(
        &mut stdout,
        &json!({
            "duration_ms": duration_ms,
            "waveform": waveform.as_slice(),
        }),
    )?;
    writeln!(stdout)?;
    Ok(())
}

fn synthesize_stream(options: &Options) -> Result<()> {
    let engine = options.load()?;
    let stop = AtomicBool::new(false);
    let mut output = io::stdout().lock();
    for chunk in io::stdin().lock().lines() {
        engine.speak_stream(options.voice, &chunk?, &stop, |pcm| {
            write_pcm16(&mut output, pcm)
        })?;
    }
    Ok(())
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::File { options, output } => synthesize_file(&options, &output),
        Command::Stream { options } => synthesize_stream(&options),
        Command::Capabilities => {
            println!(
                "{}",
                json!({
                    "version": 1,
                    "sources": {
                        "cilla": { "model_files": MODEL_FILES, "voices": ["woman", "man"] }
                    }
                })
            );
            Ok(())
        }
        Command::Measure { options } => {
            let start = Instant::now();
            let pcm = options.load()?.speak(options.voice, "سلام")?;
            keryx_voice_audio::encode(io::sink(), &pcm)?;
            let (duration_ms, _) = keryx_voice_audio::preview(&pcm);
            ensure!(duration_ms > 0, "benchmark text produced no audio");
            println!("{}", json!({"elapsed_ms": start.elapsed().as_millis()}));
            Ok(())
        }
    }
}
