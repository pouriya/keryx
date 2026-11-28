//! Decrypted graph content, CSV validation, and the PNG every client draws.

use std::{f64::consts::TAU, fmt::Write};

use csv::StringRecord;
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Options, Tree};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use unicode_bidi::{BidiClass, bidi_class};
use unicode_script::{Script, UnicodeScript};
use unicode_segmentation::UnicodeSegmentation;

use crate::client::Secret;

/// A change to the pixels invalidates the locally sealed PNGs.
pub(crate) const RENDERER_VERSION: u32 = 2;
const WIDTH: f64 = 480.0;
const TEXT_SCALE: f64 = 0.75;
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
    Bar {
        csv: Secret,
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<Secret>,
        #[serde(skip_serializing_if = "Option::is_none")]
        x_label: Option<Secret>,
        #[serde(skip_serializing_if = "Option::is_none")]
        y_label: Option<Secret>,
        #[serde(skip_serializing_if = "Option::is_none")]
        show_values: Option<bool>,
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
    #[error("Bar requires at least one category row")]
    NoBars,
    #[error("Each bar group needs a category name")]
    BarCategory,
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
            Self::Xy { title, .. } | Self::Pie { title, .. } | Self::Bar { title, .. } => {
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
        let csv = match self {
            Self::Xy { csv, .. } | Self::Bar { csv, .. } | Self::Pie { csv, .. } => &csv.0,
        };
        let pie = matches!(self, Self::Pie { .. });
        let bar = matches!(self, Self::Bar { .. });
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
            if bar && row[0].trim().is_empty() {
                return Err(GraphError::BarCategory);
            }
            for field in row.iter().skip(usize::from(pie || bar)) {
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
            return Err(if bar {
                GraphError::NoBars
            } else {
                GraphError::NoPoints
            });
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

                chart.series_legend(&series, 274.0, Marker::Xy(show))?;
                chart.finish()
            }
            Self::Bar {
                x_label,
                y_label,
                show_values,
                ..
            } => {
                let mut categories = Vec::new();
                let mut series = Vec::new();
                self.read(|headers, row, values| {
                    if series.is_empty() {
                        series.extend(headers.iter().skip(1).map(|name| Series {
                            name: name.to_owned(),
                            values: Vec::new(),
                        }));
                    }
                    categories.push(row[0].to_owned());
                    for (series, &value) in series.iter_mut().zip(values) {
                        series.values.push(value);
                    }
                })?;
                let show_values = show_values.unwrap_or(false);
                let title = self.title();
                let x_label = x_label.as_ref().map(|label| label.0.as_str());
                let y_label = y_label.as_ref().map(|label| label.0.as_str());
                let mut chart = Chart::new(&options, 320, colors);
                chart.title(title)?;
                let axis = Axis::new(
                    series
                        .iter()
                        .flat_map(|series| series.values.iter().copied())
                        .chain([0.0]),
                    4.0,
                );
                let mut ticks = axis.ticks();
                for (index, (_, label)) in ticks.iter_mut().enumerate() {
                    let value = (axis.start + axis.step * index as f64) * axis.scale;
                    if value.is_finite() && value.abs() >= 1000.0 {
                        *label = compact_value(value);
                    }
                }
                let mut tick_width = 0.0_f64;
                for (_, label) in &ticks {
                    tick_width = tick_width.max(chart.text_width(label, 18, false)?);
                }
                let left = (tick_width + if y_label.is_some() { 46.0 } else { 21.0 }).max(60.0);
                let right = WIDTH - 22.0;
                let top = if title.is_some() { 65.0 } else { 32.0 };
                let labels_above = if x_label.is_some() { 204.0 } else { 223.0 };
                let bottom = if show_values && axis.start < 0.0 {
                    labels_above - 14.0
                } else {
                    labels_above
                };
                let y_pos = |ratio: f64| bottom - (bottom - top) * ratio;
                for (ratio, label) in &ticks {
                    let y = y_pos(*ratio);
                    chart.line((left, y), (right, y), colors.grid, 1.0)?;
                    chart.label((left - 9.0, y + 6.0), label, 18, colors.muted, "end", false)?;
                }

                let category_width = (right - left) / categories.len() as f64;
                let group_width = (0.72 * category_width).min(70.0);
                let slot_width = group_width / series.len() as f64;
                let bar_width = slot_width - (0.16 * slot_width).min(2.0);
                let zero = y_pos(axis.position(0.0));
                let label_stride = (54.0 / category_width).ceil().max(1.0) as usize;
                let mut values: Vec<BarValue> = Vec::new();
                for (index, name) in categories.iter().enumerate() {
                    let center = left + (index as f64 + 0.5) * category_width;
                    let start = center - group_width / 2.0;
                    for (column, series) in series.iter().enumerate() {
                        let number = series.values[index];
                        let value = y_pos(axis.position(number));
                        let x = start + column as f64 * slot_width + (slot_width - bar_width) / 2.0;
                        if value != zero {
                            chart.rect(
                                (x, value.min(zero)),
                                bar_width,
                                (zero - value).abs(),
                                colors.series(column),
                            )?;
                        }
                        if show_values {
                            let at = (
                                x + bar_width / 2.0,
                                value + if number < 0.0 { 12.0 } else { -5.0 },
                            );
                            let text = compact_value(number);
                            let width = chart.text_width(&text, 13, true)?;
                            let label = BarValue {
                                at,
                                text,
                                width,
                                paint: colors.series(column),
                            };
                            let within_plot =
                                at.0 - width / 2.0 >= left && at.0 + width / 2.0 <= right;
                            if within_plot
                                && !values.iter().any(|other| {
                                    let x_distance = (label.at.0 - other.at.0).abs();
                                    let y_distance = (label.at.1 - other.at.1).abs();
                                    x_distance < (label.width + other.width) / 2.0 + 3.0
                                        && y_distance < 13.0
                                })
                            {
                                values.push(label);
                            }
                        }
                    }
                    if index % label_stride == 0 {
                        let width = (category_width * label_stride as f64)
                            .min(center.min(WIDTH - center) * 2.0)
                            - 6.0;
                        if width >= 13.0 {
                            let lines = chart.fit_lines(name, 14, width)?;
                            for (line, name) in lines.iter().enumerate() {
                                chart.label(
                                    (
                                        center,
                                        labels_above + 17.0 + line as f64 * 14.0 * TEXT_SCALE,
                                    ),
                                    name,
                                    14,
                                    colors.ink,
                                    "middle",
                                    false,
                                )?;
                            }
                        }
                    }
                }

                chart.line((left, top), (left, bottom), colors.axis, 1.4)?;
                chart.line((left, zero), (right, zero), colors.axis, 1.4)?;
                for value in values {
                    chart.label(value.at, &value.text, 13, value.paint, "middle", true)?;
                }
                if let Some(label) = x_label {
                    let label = chart.fit(label, 17, false, right - left)?;
                    chart.label(
                        ((left + right) / 2.0, labels_above + 53.0),
                        &label,
                        17,
                        colors.ink,
                        "middle",
                        false,
                    )?;
                }
                if let Some(label) = y_label {
                    let label = chart.fit(label, 17, false, bottom - top + 12.0)?;
                    write!(
                        chart.svg,
                        r#"<g transform="translate(25 {}) rotate(-90)">"#,
                        (top + bottom) / 2.0
                    )?;
                    chart.label((0.0, 0.0), &label, 17, colors.ink, "middle", false)?;
                    chart.svg.push_str("</g>");
                }
                chart.series_legend(&series, 280.0, Marker::Bar)?;
                chart.finish()
            }
            Self::Pie { .. } => {
                let mut slices = Vec::new();
                self.read(|_, row, values| slices.push((row[0].to_owned(), values[0])))?;
                let title = self.title();
                let mut chart = Chart::new(&options, 320, colors);
                chart.title(title)?;
                let largest = slices
                    .iter()
                    .fold(0.0_f64, |max, (_, value)| max.max(*value));
                let total: f64 = slices.iter().map(|(_, value)| value / largest).sum();
                let mut ranked: Vec<_> = slices
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, value))| *value > 0.0)
                    .map(|(index, (name, value))| (index, name, value / largest / total))
                    .collect();
                ranked.sort_by(|a, b| b.2.total_cmp(&a.2));

                // Lay out the largest pieces outward from the top and let the two runs
                // meet at six o'clock, with the smallest pieces at the join.
                let (mut clockwise, mut counterclockwise) = (Vec::new(), Vec::new());
                let (mut clockwise_total, mut counterclockwise_total) = (0.0, 0.0);
                for slice in ranked {
                    if clockwise_total <= counterclockwise_total {
                        clockwise_total += slice.2;
                        clockwise.push(slice);
                    } else {
                        counterclockwise_total += slice.2;
                        counterclockwise.push(slice);
                    }
                }
                clockwise.extend(counterclockwise.into_iter().rev());
                let first_turn = 0.5 - clockwise_total;
                let last_turn = first_turn + 1.0;
                let count = clockwise.len();
                let center = (WIDTH / 2.0, if title.is_some() { 162.0 } else { 151.0 });
                let radius = 93.0;
                let rim = |turn: f64| {
                    let (sin, cos) = (turn * TAU).sin_cos();
                    (center.0 + radius * sin, center.1 - radius * cos)
                };

                let mut previous = first_turn;
                let mut left = Vec::new();
                let mut right = Vec::new();
                for (position, (index, name, ratio)) in clockwise.into_iter().enumerate() {
                    let next = if position + 1 == count {
                        last_turn
                    } else {
                        (previous + ratio).min(last_turn)
                    };
                    let fraction = next - previous;
                    let paint = colors.series(index);
                    let middle = if count == 1 || fraction >= 1.0 {
                        chart.circle(center, radius, paint)?;
                        1.0 / 6.0
                    } else if fraction > 0.0 {
                        let start = rim(previous);
                        let end = rim(next);
                        let large_arc = u8::from(fraction > 0.5);
                        write!(
                            chart.svg,
                            r#"<path d="M {} {} L {:.4} {:.4} A {radius} {radius} 0 {large_arc} 1 {:.4} {:.4} Z" fill="{paint}""#,
                            center.0, center.1, start.0, start.1, end.0, end.1
                        )?;
                        if fraction > 0.004 {
                            write!(
                                chart.svg,
                                r#" stroke="{}" stroke-width="1.4""#,
                                colors.background
                            )?;
                        }
                        chart.svg.push_str("/>");
                        previous + fraction / 2.0
                    } else {
                        previous = next;
                        continue;
                    };
                    let point = rim(middle);
                    let column = if point.0 >= center.0 {
                        &mut right
                    } else {
                        &mut left
                    };
                    column.push(PieLabel {
                        name,
                        point,
                        percent: ratio * 100.0,
                        paint,
                    });
                    previous = next;
                }

                let shown = chart.pie_column(&left, false, center.1, title.is_some())?
                    + chart.pie_column(&right, true, center.1, title.is_some())?;
                let hidden = slices.len() - shown;
                if hidden > 0 {
                    chart.label(
                        (WIDTH / 2.0, 304.0),
                        &format!("+{hidden}"),
                        15,
                        colors.muted,
                        "middle",
                        true,
                    )?;
                }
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

struct BarValue {
    at: (f64, f64),
    text: String,
    width: f64,
    paint: &'static str,
}

fn compact_value(value: f64) -> String {
    if value == 0.0 {
        return "0".to_owned();
    }
    let magnitude = value.abs();
    if !(0.001..999.5e12).contains(&magnitude) {
        let text = format!("{value:.2e}");
        if let Some((mantissa, exponent)) = text.split_once('e') {
            return format!(
                "{}e{exponent}",
                mantissa.trim_end_matches('0').trim_end_matches('.')
            );
        }
        return text;
    }

    for (scale, suffix) in [(1e12, "T"), (1e9, "B"), (1e6, "M"), (1e3, "K")] {
        if magnitude >= scale * 0.9995 {
            let scaled = value / scale;
            let digits = (2 - scaled.abs().log10().floor() as i32).clamp(0, 2) as usize;
            let text = format!("{scaled:.digits$}");
            let text = if digits > 0 {
                text.trim_end_matches('0').trim_end_matches('.')
            } else {
                &text
            };
            return format!("{text}{suffix}");
        }
    }

    let digits = (2 - magnitude.log10().floor() as i32).clamp(0, 5) as usize;
    let text = format!("{value:.digits$}");
    if digits > 0 {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }
}

struct PieLabel<'a> {
    name: &'a str,
    point: (f64, f64),
    percent: f64,
    paint: &'static str,
}

struct PieCallout<'a> {
    slice: &'a PieLabel<'a>,
    lines: Vec<String>,
    half_height: f64,
}

fn pie_positions(
    callouts: &[PieCallout<'_>],
    middle: f64,
    direction: f64,
    extent: f64,
) -> Option<Vec<f64>> {
    let mut previous_edge = 1.0;
    let mut positions = Vec::with_capacity(callouts.len());
    for callout in callouts {
        let anchor = (callout.slice.point.1 - middle) * direction;
        let distance = (previous_edge + callout.half_height + 3.0).max(anchor + 8.0);
        previous_edge = distance + callout.half_height;
        if previous_edge > extent {
            return None;
        }
        positions.push(middle + direction * distance);
    }
    Some(positions)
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
    Bar,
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

    fn rect(
        &mut self,
        (x, y): (f64, f64),
        width: f64,
        height: f64,
        color: &str,
    ) -> Result<(), GraphError> {
        write!(
            self.svg,
            r#"<rect x="{x:.4}" y="{y:.4}" width="{width:.4}" height="{height:.4}" fill="{color}"/>"#,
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
        // usvg shapes every text element in a left-to-right paragraph.
        // An isolate sets the direction for names beginning with Persian.
        let first_strong = value
            .chars()
            .map(bidi_class)
            .find(|class| matches!(class, BidiClass::L | BidiClass::R | BidiClass::AL));
        let rtl = matches!(first_strong, Some(BidiClass::R | BidiClass::AL));
        let mut escaped = String::new();
        if rtl {
            escaped.push('\u{2067}');
        }
        let mut arabic_span = false;
        for character in value.chars() {
            let extension = character.script_extension();
            let arabic = match character.script() {
                Script::Arabic => true,
                Script::Inherited if extension.is_inherited() => arabic_span,
                _ => !extension.is_common() && extension.contains_script(Script::Arabic),
            };
            if arabic != arabic_span {
                if arabic {
                    escaped.push_str(r#"<tspan font-family="Noto Sans Arabic">"#);
                } else {
                    escaped.push_str("</tspan>");
                }
                arabic_span = arabic;
            }
            match character {
                '&' => escaped.push_str("&amp;"),
                '<' => escaped.push_str("&lt;"),
                '>' => escaped.push_str("&gt;"),
                '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}' => escaped.push(' '),
                '\u{fffe}' | '\u{ffff}' => escaped.push(' '),
                character if character.is_control() => escaped.push(' '),
                character => escaped.push(character),
            }
        }
        if arabic_span {
            escaped.push_str("</tspan>");
        }
        if rtl {
            escaped.push('\u{2069}');
        }
        let weight = if bold { 700 } else { 400 };
        let size = f64::from(size) * TEXT_SCALE;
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
            let prefix = value[..stops[middle]].trim_end();
            let tail = &value[prefix.len()..];
            let unclosed_parenthesis = prefix.rfind('(') > prefix.rfind(')') && tail.contains(')');
            let suffix = if unclosed_parenthesis { "…)" } else { "…" };
            let candidate = format!("{prefix}{suffix}");
            if self.text_width(&candidate, size, bold)? <= width {
                best = candidate;
                lower = middle + 1;
            } else {
                upper = middle;
            }
        }
        Ok(best)
    }

    fn pie_column(
        &mut self,
        labels: &[PieLabel<'_>],
        right: bool,
        middle: f64,
        title: bool,
    ) -> Result<usize, GraphError> {
        let sign = if right { 1.0 } else { -1.0 };
        let elbow = WIDTH / 2.0 + sign * 107.0;
        let end = WIDTH / 2.0 + sign * 114.0;
        let x = WIDTH / 2.0 + sign * 120.0;
        let anchor = if right { "start" } else { "end" };
        let upper = middle - if title { 52.0 } else { 11.0 };
        let lower = 315.0 - middle;
        let mut shown = 0;
        for (direction, extent) in [(-1.0, upper), (1.0, lower)] {
            let mut ranked: Vec<_> = labels
                .iter()
                .filter(|slice| {
                    if direction > 0.0 {
                        slice.point.1 >= middle
                    } else {
                        slice.point.1 < middle
                    }
                })
                .collect();
            ranked.sort_by(|a, b| b.percent.total_cmp(&a.percent));
            let mut callouts: Vec<PieCallout<'_>> = Vec::new();
            let mut positions = Vec::new();
            for slice in ranked {
                let insert = callouts.partition_point(|callout| {
                    (callout.slice.point.1 - slice.point.1) * direction <= 0.0
                });
                callouts.insert(
                    insert,
                    PieCallout {
                        slice,
                        lines: Vec::new(),
                        half_height: 12.5,
                    },
                );
                if pie_positions(&callouts, middle, direction, extent).is_none() {
                    callouts.remove(insert);
                    continue;
                }
                let lines = self.fit_lines(slice.name, 14, 105.0)?;
                if lines.len() > 1 {
                    callouts[insert].half_height = 19.0;
                }
                callouts[insert].lines = lines;
                if let Some(new_positions) = pie_positions(&callouts, middle, direction, extent) {
                    positions = new_positions;
                } else {
                    callouts.remove(insert);
                }
            }

            shown += callouts.len();
            for (callout, y) in callouts.iter().zip(positions) {
                let slice = callout.slice;
                let (rim_x, rim_y) = slice.point;
                write!(
                    self.svg,
                    r#"<polyline points="{rim_x:.4},{rim_y:.4} {elbow},{y:.4} {end},{y:.4}" fill="none" stroke="{}" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
                    slice.paint
                )?;
                let baseline = if callout.lines.len() == 1 {
                    y - 1.5
                } else {
                    y - 7.5
                };
                for (index, line) in callout.lines.iter().enumerate() {
                    self.label(
                        (x, baseline + index as f64 * 16.0 * TEXT_SCALE),
                        line,
                        14,
                        self.colors.ink,
                        anchor,
                        false,
                    )?;
                }
                let percent = slice.percent;
                let detail = if percent > 0.0 && percent < 0.1 {
                    "<0.1%".to_owned()
                } else if (percent - percent.round()).abs() < 0.05 {
                    format!("{percent:.0}%")
                } else {
                    format!("{percent:.1}%")
                };
                self.label(
                    (x, baseline + callout.lines.len() as f64 * 16.0 * TEXT_SCALE),
                    &detail,
                    14,
                    self.colors.muted,
                    anchor,
                    true,
                )?;
            }
        }
        Ok(shown)
    }

    fn fit_lines(&self, value: &str, size: u32, width: f64) -> Result<Vec<String>, GraphError> {
        let value = value.trim();
        let single = self.fit(value, size, false, width)?;
        if single == value {
            return Ok(vec![single]);
        }

        // Fit the first line without reserving space for an ellipsis.
        let mut word_end = 0;
        for (index, character) in value.char_indices().take(300) {
            if index == 0 || !character.is_whitespace() {
                continue;
            }
            if self.text_width(value[..index].trim_end(), size, false)? > width {
                break;
            }
            word_end = index;
        }

        // Keep a final parenthetical together when it fits on the next line.
        if let Some(open) = value.rfind(" (")
            && open <= word_end
            && value.ends_with(')')
            && self.text_width(value[open..].trim(), size, false)? <= width
        {
            word_end = open;
        }

        let boundary = if word_end > 0 {
            word_end
        } else {
            single
                .strip_suffix("…)")
                .or_else(|| single.strip_suffix('…'))
                .map_or(0, str::len)
        };
        if boundary == 0 || !value.is_char_boundary(boundary) {
            return Ok(vec![single]);
        }
        let first = value[..boundary].trim_end().to_owned();
        let rest = self.fit(value[boundary..].trim_start(), size, false, width)?;
        Ok(vec![first, rest])
    }

    fn series_legend(
        &mut self,
        series: &[Series],
        top: f64,
        marker: Marker,
    ) -> Result<(), GraphError> {
        let legend_width = 404.0;
        let mut columns = 2;
        if series.len() > 4 {
            let mut widest = 0.0_f64;
            // Stop once a long name requires half a row.
            for series in series {
                let name = self.fit(&series.name, 14, false, 166.0)?;
                widest = widest.max(self.text_width(&name, 14, false)?);
                if widest + 36.0 > legend_width / 3.0 {
                    break;
                }
            }
            columns = ((legend_width / (widest + 36.0)).floor() as usize).max(2);
        }
        let column_width = legend_width / columns as f64;
        let capacity = 2 * columns;
        let limit = if series.len() > capacity {
            capacity - 1
        } else {
            series.len()
        };
        for (index, series) in series.iter().take(limit).enumerate() {
            let x = 61.0 + (index % columns) as f64 * column_width;
            let y = top + (index / columns) as f64 * 25.0;
            let lines = self.fit_lines(&series.name, 14, column_width - 36.0)?;
            let color = self.colors.series(index);
            let marker_y = y - 4.5;
            match marker {
                Marker::Bar => self.rect((x + 3.5, marker_y - 5.0), 9.0, 10.0, color)?,
                Marker::Xy(show) => {
                    if matches!(show, Show::Lines | Show::Both) {
                        self.line((x, marker_y), (x + 15.0, marker_y), color, 2.7)?;
                    }
                    if matches!(show, Show::Points | Show::Both) {
                        self.circle((x + 7.5, marker_y), 3.4, color)?;
                    }
                }
            }
            for (line, name) in lines.iter().enumerate() {
                self.label(
                    (x + 22.0, y + line as f64 * 13.0 * TEXT_SCALE),
                    name,
                    14,
                    self.colors.ink,
                    "start",
                    false,
                )?;
            }
        }
        let remaining = series.len() - limit;
        if remaining > 0 {
            self.label(
                (61.0 + (columns - 1) as f64 * column_width, top + 25.0),
                &format!("+{remaining}"),
                14,
                self.colors.muted,
                "start",
                true,
            )?;
        }
        Ok(())
    }
}
