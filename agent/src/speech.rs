//! Configured speech commands. The agent probes their CLI contract and runs one child per file.

use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Component, Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

const MEASURE_LIMIT: Duration = Duration::from_secs(20);

#[derive(Default, Deserialize)]
pub struct Settings {
    pub stt: Option<Stt>,
    pub tts: Option<Tts>,
    #[serde(skip)]
    pub stt_measure: Option<Speed>,
    #[serde(skip)]
    pub tts_measure: Option<Speed>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Speed {
    Fast,
    Normal,
    Slow,
}

impl From<Duration> for Speed {
    fn from(elapsed: Duration) -> Self {
        if elapsed <= Duration::from_secs(2) {
            Self::Fast
        } else if elapsed <= Duration::from_secs(10) {
            Self::Normal
        } else {
            Self::Slow
        }
    }
}

#[derive(Deserialize)]
pub struct Stt {
    #[serde(flatten)]
    command: Tool,
    language: String,
    #[serde(skip)]
    languages: Vec<String>,
}

#[derive(Deserialize)]
pub struct Tts {
    #[serde(flatten)]
    command: Tool,
    voice: String,
    #[serde(skip)]
    voices: Vec<String>,
}

#[derive(Deserialize)]
struct Tool {
    binary: PathBuf,
    source: String,
    model: PathBuf,
    #[serde(default = "one_thread")]
    threads: u32,
}

fn one_thread() -> u32 {
    1
}

#[derive(Deserialize)]
struct Capabilities {
    version: u32,
    sources: BTreeMap<String, Source>,
}

#[derive(Deserialize)]
struct Measurement {
    elapsed_ms: u64,
}

#[derive(Deserialize)]
struct Source {
    model_files: Vec<PathBuf>,
    #[serde(default)]
    languages: Vec<String>,
    #[serde(default)]
    voices: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the speech command took too long")]
    Timeout,
    #[error("the speech command failed with {0}")]
    Exit(ExitStatus),
    #[error("the speech command could not be run: {0}")]
    Io(#[from] std::io::Error),
    #[error("the speech command returned an invalid result")]
    Result,
}

#[derive(Deserialize, Serialize)]
pub struct Transcript {
    text: String,
    segments: Vec<Segment>,
}

#[derive(Deserialize, Serialize)]
struct Segment {
    start_us: u64,
    end_us: u64,
    text: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Preview {
    pub duration_ms: u64,
    pub waveform: Vec<u8>,
}

impl Preview {
    pub fn valid(&self) -> bool {
        self.duration_ms > 0 && self.waveform.len() == 64
    }
}

impl Settings {
    pub fn stt_configured(&self) -> bool {
        self.stt_measure.is_some()
    }

    pub fn tts_configured(&self) -> bool {
        self.tts_measure.is_some()
    }

    /// Probes capabilities and allows each configured tool up to 20 seconds to measure inference.
    pub fn probe(&mut self, limit: Duration, problems: &mut Vec<String>) {
        if self.stt.is_none() && self.tts.is_none() {
            return;
        }
        let runtime = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime,
            Err(error) => {
                problems.push(format!("could not start the voice probe: {error}"));
                return;
            }
        };
        if let Some(stt) = &mut self.stt {
            let result: Result<()> = runtime.block_on(async {
                let source = stt.command.probe(limit).await?;
                ensure!(
                    source.languages.contains(&stt.language),
                    "language {:?} is unavailable for source {:?}",
                    stt.language,
                    stt.command.source
                );
                self.stt_measure = Some(stt.command.measure("--language", &stt.language).await?);
                stt.languages = source.languages;
                Ok(())
            });
            if let Err(error) = result {
                problems.push(format!("voice.stt: {error:#}"));
                if matches!(error.downcast_ref::<Error>(), Some(Error::Timeout)) {
                    return;
                }
            }
        }
        if let Some(tts) = &mut self.tts {
            let result: Result<()> = runtime.block_on(async {
                let source = tts.command.probe(limit).await?;
                ensure!(
                    source.voices.contains(&tts.voice),
                    "voice {:?} is unavailable for source {:?}",
                    tts.voice,
                    tts.command.source
                );
                self.tts_measure = Some(tts.command.measure("--voice", &tts.voice).await?);
                tts.voices = source.voices;
                Ok(())
            });
            if let Err(error) = result {
                problems.push(format!("voice.tts: {error:#}"));
            }
        }
    }
}

impl Tool {
    async fn probe(&self, limit: Duration) -> Result<Source> {
        ensure!(self.binary.is_absolute(), "binary must be an absolute path");
        ensure!(self.model.is_absolute(), "model must be an absolute path");
        ensure!(
            self.binary.is_file(),
            "binary {} is unavailable",
            self.binary.display()
        );
        ensure!(
            (1..=256).contains(&self.threads),
            "threads must be between 1 and 256"
        );

        let output = execute(Command::new(&self.binary).arg("capabilities"), None, limit)
            .await
            .with_context(|| format!("could not probe {}", self.binary.display()))?;
        let mut capabilities: Capabilities =
            serde_json::from_slice(&output).context("binary returned invalid capabilities")?;
        ensure!(
            capabilities.version == 1,
            "binary has unsupported CLI version {}",
            capabilities.version
        );
        let source = capabilities
            .sources
            .remove(&self.source)
            .with_context(|| format!("source {:?} is unavailable", self.source))?;
        ensure!(
            !source.model_files.is_empty(),
            "source reports no model files"
        );
        for file in &source.model_files {
            let path = if file == Path::new(".") {
                self.model.clone()
            } else {
                ensure!(
                    !file.as_os_str().is_empty()
                        && file
                            .components()
                            .all(|part| matches!(part, Component::Normal(_))),
                    "source reports an invalid relative model file"
                );
                self.model.join(file)
            };
            ensure!(
                path.is_file(),
                "model file {} is unavailable",
                path.display()
            );
            File::open(&path)
                .with_context(|| format!("model file {} is not readable", path.display()))?;
        }
        Ok(source)
    }

    async fn measure(&self, option: &str, value: &str) -> Result<Speed> {
        let mut command = self.command("measure");
        command.arg(option).arg(value);
        let output = match execute(&mut command, None, MEASURE_LIMIT).await {
            Err(Error::Timeout) => {
                return Err(Error::Timeout).context(
                    "startup measurement exceeded 20 seconds. Increase CPU allocation or disable this tool in agent.toml",
                );
            }
            result => result.context("startup measurement failed")?,
        };
        let measured: Measurement =
            serde_json::from_slice(&output).context("invalid startup measurement result")?;
        Ok(Duration::from_millis(measured.elapsed_ms).into())
    }

    fn command(&self, operation: &str) -> Command {
        let mut command = Command::new(&self.binary);
        command
            .arg(operation)
            .arg("--source")
            .arg(&self.source)
            .arg("--model")
            .arg(&self.model)
            .arg("--threads")
            .arg(self.threads.to_string());
        command
    }
}

impl Stt {
    pub fn language<'a>(&'a self, choice: Option<&'a str>) -> Option<&'a str> {
        let language = choice.unwrap_or(&self.language);
        self.languages
            .iter()
            .any(|value| value == language)
            .then_some(language)
    }

    pub async fn transcribe(
        &self,
        input: &Path,
        language: &str,
        limit: Duration,
    ) -> Result<Transcript, Error> {
        let bytes = execute(
            self.command
                .command("file")
                .arg("--input")
                .arg(input)
                .arg("--language")
                .arg(language),
            None,
            limit,
        )
        .await?;
        let transcript: Transcript = serde_json::from_slice(&bytes).map_err(|_| Error::Result)?;
        if transcript
            .segments
            .iter()
            .any(|segment| segment.end_us < segment.start_us)
        {
            return Err(Error::Result);
        }
        Ok(transcript)
    }
}

impl Tts {
    pub fn voice<'a>(&'a self, choice: Option<&'a str>) -> Option<&'a str> {
        let voice = choice.unwrap_or(&self.voice);
        self.voices
            .iter()
            .any(|value| value == voice)
            .then_some(voice)
    }

    pub async fn synthesize(
        &self,
        text: &str,
        output: &Path,
        voice: &str,
        limit: Duration,
    ) -> Result<Preview, Error> {
        let bytes = execute(
            self.command
                .command("file")
                .arg("--output")
                .arg(output)
                .arg("--voice")
                .arg(voice),
            Some(text.as_bytes()),
            limit,
        )
        .await?;
        let preview: Preview = serde_json::from_slice(&bytes).map_err(|_| Error::Result)?;
        if !preview.valid()
            || !output
                .metadata()
                .is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0)
        {
            return Err(Error::Result);
        }
        Ok(preview)
    }
}

async fn execute(
    command: &mut Command,
    input: Option<&[u8]>,
    limit: Duration,
) -> Result<Vec<u8>, Error> {
    if limit.is_zero() {
        return Err(Error::Timeout);
    }
    let mut child = command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        // The tool can include speech or input text in diagnostics.
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let stdin = child.stdin.take();
    let mut stdout = child.stdout.take().expect("stdout was piped");
    let exchange = async {
        let send = async {
            if let (Some(mut stdin), Some(input)) = (stdin, input) {
                match stdin.write_all(input).await {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => {}
                    Err(error) => return Err(error),
                }
            }
            Ok(())
        };
        let read = async {
            let mut bytes = Vec::new();
            stdout.read_to_end(&mut bytes).await?;
            Ok(bytes)
        };
        tokio::try_join!(child.wait(), send, read)
    };
    match tokio::time::timeout(limit, exchange).await {
        Ok(Ok((status, (), output))) if status.success() => Ok(output),
        Ok(Ok((status, (), _))) => Err(Error::Exit(status)),
        Ok(Err(error)) => {
            let _ = child.kill().await;
            Err(Error::Io(error))
        }
        Err(_) => {
            let _ = child.kill().await;
            Err(Error::Timeout)
        }
    }
}
