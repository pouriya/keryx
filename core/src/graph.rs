//! Decrypted graph content, CSV validation, and the PNG every client draws.

use std::{f64::consts::TAU, fmt::Write};

use csv::StringRecord;
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Options, Tree};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use unicode_segmentation::UnicodeSegmentation;

use crate::client::Secret;

/// A change to the pixels invalidates the locally sealed PNGs.
pub(crate) const RENDERER_VERSION: u32 = 1;
const WIDTH: f64 = 480.0;
const FONT: &str = "Noto Sans, Noto Sans Arabic";

#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Graph {
    Xy {
        csv: Secret,
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<Secret>,
        show: Show,
        #[serde(skip_serializing_if = "Option::is_none")]
        x_label: Option<Secret>,
        #[serde(skip_serializing_if = "Option::is_none")]
        y_label: Option<Secret>,
    },
    Pie {
        csv: Secret,
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<Secret>,
    },
}

#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Show {
    Points,
    Lines,
    Both,
}

/// The chat's effective theme. It only affects this device's image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    Light,
    Dark,
}

/// A PNG to show and, on a cache miss, a replacement sealed copy to store.
pub struct GraphImage {
    pub png: Vec<u8>,
    pub sealed: Option<Vec<u8>>,
}

#[derive(Debug, Error)]
pub enum GraphImageError {
    #[error(transparent)]
    Render(#[from] GraphError),
    #[error(transparent)]
    Cache(#[from] crate::mls::MlsError),
}

#[derive(Debug, Error)]
pub enum GraphError {
    #[error("CSV requires named column headers")]
    Headers,
    #[error("Graph CSV rows must have the same width as the header")]
    RowWidth,
    #[error("Graph CSV numeric fields must contain finite numbers")]
    Number,
    #[error("X/Y requires at least one data row")]
    NoPoints,
    #[error("Pie requires exactly two columns: name and value")]
    PieColumns,
    #[error("Each pie slice needs a name and a nonnegative value")]
    PieValue,
    #[error("Pie requires at least one positive value")]
    NoSlices,
    #[error("Could not write graph SVG")]
    Format(#[from] std::fmt::Error),
    #[error("Could not read graph SVG")]
    Svg(#[from] resvg::usvg::Error),
    #[error("Could not allocate graph pixels")]
    Pixels,
    #[error("Could not encode graph PNG")]
    Png(#[source] Box<dyn std::error::Error + Send + Sync>),
}

impl Graph {
    pub(crate) fn title(&self) -> Option<&str> {
        match self {
            Self::Xy { title, .. } | Self::Pie { title, .. } => {
                title.as_ref().map(|title| title.0.as_str())
            }
        }
    }

    /// Checks the CSV without drawing the chart.
    pub fn check(&self) -> Result<(), GraphError> {
        self.read(|_, _, _| {})
    }

    fn read(
        &self,
        mut point: impl FnMut(&StringRecord, &StringRecord, &[f64]),
    ) -> Result<(), GraphError> {
        let (csv, pie) = match self {
            Self::Xy { csv, .. } => (&csv.0, false),
            Self::Pie { csv, .. } => (&csv.0, true),
        };
        let mut reader = csv::Reader::from_reader(csv.as_bytes());
        let Ok(headers) = reader.headers() else {
            return Err(GraphError::Headers);
        };
        if headers.len() < 2 || headers.iter().any(|header| header.trim().is_empty()) {
            return Err(GraphError::Headers);
        }
        if pie && headers.len() != 2 {
            return Err(GraphError::PieColumns);
        }
        let headers = headers.clone();
        let mut has_row = false;
        let mut positive = false;
        let mut values = Vec::with_capacity(headers.len());
        for row in reader.records() {
            let Ok(row) = row else {
                return Err(GraphError::RowWidth);
            };
            has_row = true;
            if pie && row[0].trim().is_empty() {
                return Err(GraphError::PieValue);
            }
            for field in row.iter().skip(usize::from(pie)) {
                let Ok(value) = field.trim().parse::<f64>() else {
                    return Err(GraphError::Number);
                };
                if !value.is_finite() {
                    return Err(GraphError::Number);
                }
                if pie {
                    if value < 0.0 {
                        return Err(GraphError::PieValue);
                    }
                    positive |= value > 0.0;
                }
                values.push(value);
            }
            point(&headers, &row, &values);
            values.clear();
        }
        if pie && !positive {
            return Err(GraphError::NoSlices);
        }
        if !has_row {
            return Err(GraphError::NoPoints);
        }
        Ok(())
    }

    /// Draws a validated chart as a fixed-size, theme-specific PNG. Its caption stays separate.
    pub fn render(&self, theme: Theme) -> Result<Vec<u8>, GraphError> {
        let mut options = Options::default();
        let fonts = options.fontdb_mut();
        for font in [
            include_bytes!("../fonts/graph/NotoSans-Regular.ttf").as_slice(),
            include_bytes!("../fonts/graph/NotoSans-Bold.ttf").as_slice(),
            include_bytes!("../fonts/graph/NotoSansArabic-Regular.ttf").as_slice(),
            include_bytes!("../fonts/graph/NotoSansArabic-Bold.ttf").as_slice(),
        ] {
            fonts.load_font_data(font.to_vec());
        }
        let colors = colors(theme);
        let svg = match self {
            Self::Xy {
                x_label,
                y_label,
                show,
                ..
            } => {
                let show = *show;
                let mut x = Vec::new();
                let mut series = Vec::new();
                self.read(|headers, _, values| {
                    if series.is_empty() {
                        for name in headers.iter().skip(1) {
                            series.push(Series {
                                name: name.to_owned(),
                                values: Vec::new(),
                            });
                        }
                    }
                    x.push(values[0]);
                    for (series, value) in series.iter_mut().zip(&values[1..]) {
                        series.values.push(*value);
                    }
                })?;
                let title = self.title();
                let x_label = x_label.as_ref().map(|label| label.0.as_str());
                let y_label = y_label.as_ref().map(|label| label.0.as_str());
                let mut chart = Chart::new(&options, 320, colors);
                chart.title(title)?;
                let x_axis = Axis::new(x.iter().copied(), 4.0);
                let y_axis = Axis::new(
                    series
                        .iter()
                        .flat_map(|series| series.values.iter().copied()),
                    4.0,
                );
                let y_ticks = y_axis.ticks();
                let mut y_tick_width = 0.0_f64;
                for (_, label) in &y_ticks {
                    y_tick_width = y_tick_width.max(chart.text_width(label, 18, false)?);
                }
                let x_ticks = x_axis.ticks();
                let last_x_width = match x_ticks.last() {
                    Some((_, label)) => chart.text_width(label, 18, false)?,
                    None => 0.0,
                };

                let left = (y_tick_width + if y_label.is_some() { 46.0 } else { 21.0 }).max(60.0);
                let right = WIDTH - (last_x_width / 2.0 + 8.0).max(25.0);
                let top = if title.is_some() { 65.0 } else { 32.0 };
                let bottom = if x_label.is_some() { 202.0 } else { 223.0 };
                let x_pos = |ratio: f64| left + (right - left) * ratio;
                let y_pos = |ratio: f64| bottom - (bottom - top) * ratio;

                for (ratio, label) in &y_ticks {
                    let y = y_pos(*ratio);
                    chart.line((left, y), (right, y), colors.grid, 1.0)?;
                    chart.label((left - 9.0, y + 6.0), label, 18, colors.muted, "end", false)?;
                }
                for (ratio, label) in &x_ticks {
                    let x = x_pos(*ratio);
                    chart.line((x, top), (x, bottom), colors.grid, 1.0)?;
                    chart.label((x, bottom + 23.0), label, 18, colors.muted, "middle", false)?;
                }
                chart.line((left, top), (left, bottom), colors.axis, 1.4)?;
                chart.line((left, bottom), (right, bottom), colors.axis, 1.4)?;

                let clip_width = right - left + 9.0;
                let clip_height = bottom - top + 9.0;
                write!(
                    chart.svg,
                    r#"<defs><clipPath id="plot"><rect x="{}" y="{}" width="{clip_width}" height="{clip_height}"/></clipPath></defs><g clip-path="url(#plot)">"#,
                    left - 4.5,
                    top - 4.5
                )?;
                for (index, series) in series.iter().enumerate() {
                    let color = colors.series(index);
                    let points = x
                        .iter()
                        .zip(&series.values)
                        .map(|(&x, &y)| (x_pos(x_axis.position(x)), y_pos(y_axis.position(y))));
                    if matches!(show, Show::Lines | Show::Both) && x.len() > 1 {
                        write!(
                            chart.svg,
                            r#"<polyline fill="none" stroke="{color}" stroke-width="3.2" stroke-linecap="round" stroke-linejoin="round" points=""#
                        )?;
                        for (x, y) in points.clone() {
                            write!(chart.svg, "{x:.3},{y:.3} ")?;
                        }
                        chart.svg.push_str("\"/>");
                    }
                    if matches!(show, Show::Points | Show::Both) || x.len() == 1 {
                        for (x, y) in points {
                            chart.circle((x, y), 4.0, color)?;
                        }
                    }
                }
                chart.svg.push_str("</g>");

                if let Some(label) = x_label {
                    let label = chart.fit(label, 20, false, right - left)?;
                    chart.label(
                        ((left + right) / 2.0, bottom + 49.0),
                        &label,
                        20,
                        colors.ink,
                        "middle",
                        false,
                    )?;
                }
                if let Some(label) = y_label {
                    let label = chart.fit(label, 20, false, bottom - top + 12.0)?;
                    write!(
                        chart.svg,
                        r#"<g transform="translate(25 {}) rotate(-90)">"#,
                        (top + bottom) / 2.0
                    )?;
                    chart.label((0.0, 0.0), &label, 20, colors.ink, "middle", false)?;
                    chart.svg.push_str("</g>");
                }

                let items = series.iter().map(|series| (series.name.as_str(), None));
                chart.legend(items, 278.0, 2, Marker::Xy(show))?;
                chart.finish()
            }
            Self::Pie { .. } => {
                let mut slices = Vec::new();
                self.read(|_, row, values| slices.push((row[0].to_owned(), values[0])))?;
                let title = self.title();
                let mut chart = Chart::new(&options, 480, colors);
                chart.title(title)?;
                let largest = slices
                    .iter()
                    .fold(0.0_f64, |largest, (_, value)| largest.max(*value));
                let total: f64 = slices.iter().map(|(_, value)| value / largest).sum();
                let last = slices
                    .iter()
                    .rposition(|(_, value)| *value > 0.0)
                    .unwrap_or_default();
                let center = (WIDTH / 2.0, if title.is_some() { 201.0 } else { 182.0 });
                let radius = 132.0;
                let rim = |turn: f64| {
                    let (sin, cos) = (turn * TAU).sin_cos();
                    (center.0 + radius * sin, center.1 - radius * cos)
                };
                let mut previous = 0.0_f64;
                for (index, (_, value)) in slices.iter().enumerate() {
                    let next = if index == last {
                        1.0
                    } else {
                        (previous + value / largest / total).min(1.0)
                    };
                    let fraction = next - previous;
                    if fraction >= 1.0 {
                        chart.circle(center, radius, colors.series(index))?;
                    } else if fraction > 0.0 {
                        let start = rim(previous);
                        let end = rim(next);
                        let large_arc = u8::from(fraction > 0.5);
                        let paint = colors.series(index);
                        write!(
                            chart.svg,
                            r#"<path d="M {} {} L {:.3} {:.3} A {radius} {radius} 0 {large_arc} 1 {:.3} {:.3} Z" fill="{paint}""#,
                            center.0, center.1, start.0, start.1, end.0, end.1
                        )?;
                        if fraction > 0.004 {
                            write!(
                                chart.svg,
                                r#" stroke="{}" stroke-width="2""#,
                                colors.background
                            )?;
                        }
                        chart.svg.push_str("/>");
                    }
                    previous = next;
                }
                let items = slices.iter().map(|(name, value)| {
                    let percent = value / largest / total * 100.0;
                    let label = if percent > 0.0 && percent < 0.1 {
                        "<0.1%".to_owned()
                    } else if (percent - percent.round()).abs() < 0.05 {
                        format!("{percent:.0}%")
                    } else {
                        format!("{percent:.1}%")
                    };
                    (name.as_str(), Some(label))
                });
                chart.legend(items, 368.0, 4, Marker::Pie)?;
                chart.finish()
            }
        };
        let tree = Tree::from_str(&svg, &options)?;
        let size = tree.size().to_int_size();
        let Some(mut pixmap) = Pixmap::new(size.width(), size.height()) else {
            return Err(GraphError::Pixels);
        };
        resvg::render(&tree, Transform::identity(), &mut pixmap.as_mut());
        match pixmap.encode_png() {
            Ok(png) => Ok(png),
            Err(error) => Err(GraphError::Png(Box::new(error))),
        }
    }
}

struct Colors {
    background: &'static str,
    ink: &'static str,
    muted: &'static str,
    grid: &'static str,
    axis: &'static str,
    series: [&'static str; 8],
}

impl Colors {
    fn series(&self, index: usize) -> &'static str {
        self.series[index % self.series.len()]
    }
}

fn colors(theme: Theme) -> &'static Colors {
    match theme {
        Theme::Light => &Colors {
            background: "#ffffff",
            ink: "#16283b",
            muted: "#485b6e",
            grid: "#dfe7ef",
            axis: "#8698ab",
            series: [
                "#2767bd", "#07806c", "#bf5727", "#8246aa", "#bd3a67", "#6a700b", "#007c9b",
                "#815939",
            ],
        },
        Theme::Dark => &Colors {
            background: "#141b24",
            ink: "#f4f6f8",
            muted: "#b4c0ce",
            grid: "#2f3c4d",
            axis: "#708399",
            series: [
                "#76adff", "#46d8b8", "#ff9a62", "#c89af3", "#ff8cb4", "#c2cf64", "#64cce6",
                "#cfa37c",
            ],
        },
    }
}

struct Series {
    name: String,
    values: Vec<f64>,
}

struct Axis {
    exponent: i32,
    scale: f64,
    start: f64,
    step: f64,
    intervals: usize,
}

impl Axis {
    fn new(values: impl Iterator<Item = f64>, divisions: f64) -> Self {
        let (mut min, mut max) = values
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), value| {
                (min.min(value), max.max(value))
            });
        let largest = min.abs().max(max.abs());
        let exponent = if largest > 0.0 && !(0.001..1_000_000.0).contains(&largest) {
            (largest.log10().floor() as i32).clamp(-308, 308)
        } else {
            0
        };
        let scale = 10.0_f64.powi(exponent);
        min /= scale;
        max /= scale;
        let magnitude = min.abs().max(max.abs());
        if max - min < magnitude * 1e-9 || min == max {
            let padding = if magnitude == 0.0 {
                1.0
            } else {
                0.1 * magnitude
            };
            min -= padding;
            max += padding;
        }
        let raw_step = (max - min) / divisions;
        let decade = 10.0_f64.powf(raw_step.log10().floor());
        let step = [1.0, 2.0, 2.5, 5.0, 10.0]
            .into_iter()
            .map(|factor| factor * decade)
            .find(|&step| step >= raw_step * (1.0 - 1e-12))
            .unwrap_or(10.0 * decade);
        let start = (min / step + 1e-10).floor() * step;
        let intervals = ((max - start) / step - 1e-10).ceil() as usize;
        Self {
            exponent,
            scale,
            start,
            step,
            intervals,
        }
    }

    fn position(&self, value: f64) -> f64 {
        ((value / self.scale - self.start) / (self.step * self.intervals as f64)).clamp(0.0, 1.0)
    }

    fn ticks(&self) -> Vec<(f64, String)> {
        let decimals = (-self.step.log10().floor() as i32 + 1).clamp(0, 12) as usize;
        (0..=self.intervals)
            .map(|index| {
                let value = self.start + self.step * index as f64;
                let value = if value.abs() < self.step * 1e-8 {
                    0.0
                } else {
                    value
                };
                let fixed = format!("{value:.decimals$}");
                let fixed = if decimals > 0 {
                    fixed.trim_end_matches('0').trim_end_matches('.')
                } else {
                    &fixed
                };
                let label = if self.exponent != 0 && value != 0.0 {
                    format!("{fixed}e{}", self.exponent)
                } else {
                    fixed.to_owned()
                };
                (index as f64 / self.intervals as f64, label)
            })
            .collect()
    }
}

#[derive(Clone, Copy)]
enum Marker {
    Xy(Show),
    Pie,
}

struct Chart<'a> {
    options: &'a Options<'a>,
    colors: &'static Colors,
    svg: String,
}

impl<'a> Chart<'a> {
    fn new(options: &'a Options<'a>, height: u32, colors: &'static Colors) -> Self {
        Self {
            options,
            colors,
            svg: format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="1440" height="{}" viewBox="0 0 {WIDTH} {height}"><rect width="{WIDTH}" height="{height}" fill="{}"/>"#,
                height * 3,
                colors.background
            ),
        }
    }

    fn finish(mut self) -> String {
        self.svg.push_str("</svg>");
        self.svg
    }

    fn title(&mut self, title: Option<&str>) -> Result<(), GraphError> {
        if let Some(title) = title {
            let title = self.fit(title, 26, true, WIDTH - 40.0)?;
            self.label(
                (WIDTH / 2.0, 42.0),
                &title,
                26,
                self.colors.ink,
                "middle",
                true,
            )?;
        }
        Ok(())
    }

    fn line(
        &mut self,
        (x1, y1): (f64, f64),
        (x2, y2): (f64, f64),
        color: &str,
        width: f64,
    ) -> Result<(), GraphError> {
        write!(
            self.svg,
            r#"<line x1="{x1:.3}" y1="{y1:.3}" x2="{x2:.3}" y2="{y2:.3}" stroke="{color}" stroke-width="{width}" stroke-linecap="round"/>"#
        )?;
        Ok(())
    }

    fn circle(&mut self, (x, y): (f64, f64), radius: f64, color: &str) -> Result<(), GraphError> {
        write!(
            self.svg,
            r#"<circle cx="{x:.3}" cy="{y:.3}" r="{radius}" fill="{color}"/>"#
        )?;
        Ok(())
    }

    fn label(
        &mut self,
        (x, y): (f64, f64),
        value: &str,
        size: u32,
        color: &str,
        anchor: &str,
        bold: bool,
    ) -> Result<(), GraphError> {
        let mut escaped = String::new();
        for character in value.chars() {
            match character {
                '&' => escaped.push_str("&amp;"),
                '<' => escaped.push_str("&lt;"),
                '>' => escaped.push_str("&gt;"),
                '\n' | '\r' | '\t' => escaped.push(' '),
                '\u{fffe}' | '\u{ffff}' => escaped.push(' '),
                character if character.is_control() => escaped.push(' '),
                character => escaped.push(character),
            }
        }
        let weight = if bold { 700 } else { 400 };
        write!(
            self.svg,
            r#"<text x="{x:.3}" y="{y:.3}" font-family="{FONT}" font-size="{size}" font-weight="{weight}" text-anchor="{anchor}" fill="{color}">{}</text>"#,
            escaped
        )?;
        Ok(())
    }

    fn text_width(&self, value: &str, size: u32, bold: bool) -> Result<f64, GraphError> {
        let mut text = Self::new(self.options, 100, self.colors);
        text.svg.push_str(r#"<g id="measure">"#);
        text.label((0.0, 30.0), value, size, self.colors.ink, "start", bold)?;
        text.svg.push_str("</g>");
        let tree = Tree::from_str(&text.finish(), self.options)?;
        let width = tree
            .node_by_id("measure")
            .and_then(|node| node.abs_bounding_box())
            .map_or(0.0, |bounds| f64::from(bounds.width()) / 3.0);
        Ok(width.ceil() + 2.0)
    }

    fn fit(&self, value: &str, size: u32, bold: bool, width: f64) -> Result<String, GraphError> {
        // Bound the amount of text shaped for a single label, and keep whole graphemes.
        let mut stops: Vec<usize> = value
            .grapheme_indices(true)
            .take(101)
            .map(|(index, _)| index)
            .collect();
        if stops.len() <= 100 {
            if self.text_width(value, size, bold)? <= width {
                return Ok(value.to_owned());
            }
            stops.push(value.len());
        }
        let mut best = "…".to_owned();
        let (mut lower, mut upper) = (0, stops.len());
        while lower < upper {
            let middle = (lower + upper) / 2;
            let candidate = format!("{}…", value[..stops[middle]].trim_end());
            if self.text_width(&candidate, size, bold)? <= width {
                best = candidate;
                lower = middle + 1;
            } else {
                upper = middle;
            }
        }
        Ok(best)
    }

    fn legend<'b>(
        &mut self,
        mut items: impl ExactSizeIterator<Item = (&'b str, Option<String>)>,
        top: f64,
        rows: usize,
        marker: Marker,
    ) -> Result<(), GraphError> {
        let mut row = 0;
        let mut x = 26.0;
        let end = WIDTH - 26.0;
        let gap = 20.0;
        let mut index = 0;
        while let Some((name, detail)) = items.next() {
            let detail_width = detail.as_ref().map_or(Ok(0.0), |text| {
                self.text_width(text, 17, true).map(|width| width + 8.0)
            })?;
            let name = self.fit(name, 18, false, (end - 26.0) - 28.0 - detail_width)?;
            let name_width = self.text_width(&name, 18, false)?;
            let item_width = 28.0 + name_width + detail_width;
            if x + item_width > end && row + 1 < rows {
                row += 1;
                x = 26.0;
            }
            let y = top + row as f64 * 27.0;
            let more = format!("+{}", items.len() + 1);
            let overflow_width = if items.len() > 0 {
                self.text_width(&more, 18, true)? + gap
            } else {
                0.0
            };
            if row + 1 == rows && x + item_width + overflow_width > end {
                self.label((end, y), &more, 18, self.colors.muted, "end", true)?;
                break;
            }
            if matches!(marker, Marker::Xy(Show::Lines | Show::Both)) {
                self.line(
                    (x, y - 6.0),
                    (x + 19.0, y - 6.0),
                    self.colors.series(index),
                    3.2,
                )?;
            }
            if !matches!(marker, Marker::Xy(Show::Lines)) {
                let radius = if matches!(marker, Marker::Pie) {
                    6.5
                } else {
                    4.0
                };
                self.circle((x + 9.5, y - 6.0), radius, self.colors.series(index))?;
            }
            self.label((x + 28.0, y), &name, 18, self.colors.ink, "start", false)?;
            if let Some(detail) = detail {
                self.label(
                    (x + 28.0 + name_width + 8.0, y),
                    &detail,
                    17,
                    self.colors.muted,
                    "start",
                    true,
                )?;
            }
            x += item_width + gap;
            index += 1;
        }
        Ok(())
    }
}
