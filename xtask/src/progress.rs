//! `cargo xtask progress`: draws the README's progress map from
//! `docs/progress.toml`.
//!
//! Writes `docs/progress-dark.svg`, `docs/progress-light.svg`, and the
//! summary table between the `progress` markers in `README.md`. With
//! `--check` it writes nothing and fails when any of them is out of date.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

const DATA: &str = "docs/progress.toml";
const README: &str = "README.md";
const START: &str = "<!-- progress:start -->";
const END: &str = "<!-- progress:end -->";

#[derive(Deserialize)]
struct Data {
    area: Vec<Area>,
}

#[derive(Deserialize)]
struct Area {
    name: String,
    items: Vec<Item>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    name: String,
    status: Status,
    #[serde(default)]
    milestone: Option<String>,
    #[serde(default = "one")]
    weight: u32,
}

fn one() -> u32 {
    1
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
enum Status {
    Done,
    Partial,
    Stub,
    Planned,
}

/// What a tile shows: a status, or for planned work its milestone.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Done,
    Partial,
    Stub,
    M5,
    M6,
    Later,
}

impl Kind {
    const ALL: [Kind; 6] = [
        Kind::Done,
        Kind::Partial,
        Kind::Stub,
        Kind::M5,
        Kind::M6,
        Kind::Later,
    ];

    fn of(item: &Item) -> Result<Kind> {
        Ok(match item.status {
            Status::Done => Kind::Done,
            Status::Partial => Kind::Partial,
            Status::Stub => Kind::Stub,
            Status::Planned => match item.milestone.as_deref() {
                Some("M5") => Kind::M5,
                Some("M6") => Kind::M6,
                Some("later") => Kind::Later,
                other => bail!(
                    "{}: planned items need milestone M5, M6 or later, not {other:?}",
                    item.name
                ),
            },
        })
    }

    fn label(self) -> &'static str {
        match self {
            Kind::Done => "Done",
            Kind::Partial => "Partial",
            Kind::Stub => "Stub",
            Kind::M5 => "Planned: milestone 5",
            Kind::M6 => "Planned: milestone 6",
            Kind::Later => "Planned: later",
        }
    }

    fn planned(self) -> bool {
        matches!(self, Kind::M5 | Kind::M6 | Kind::Later)
    }

    /// Progress credit per tile, in halves.
    fn halves(self) -> u32 {
        match self {
            Kind::Done => 2,
            Kind::Partial => 1,
            _ => 0,
        }
    }
}

struct Palette {
    background: &'static str,
    text: &'static str,
    dim: &'static str,
    kinds: [&'static str; 6],
}

const DARK: Palette = Palette {
    background: "#0d1117",
    text: "#e6edf3",
    dim: "#8b949e",
    kinds: [
        "#2ea043", "#d29922", "#db6d28", "#388bfd", "#a371f7", "#6e7681",
    ],
};

const LIGHT: Palette = Palette {
    background: "#ffffff",
    text: "#1f2328",
    dim: "#59636e",
    kinds: [
        "#1a7f37", "#bf8700", "#bc4c00", "#0969da", "#8250df", "#818b98",
    ],
};

impl Palette {
    fn color(&self, kind: Kind) -> &'static str {
        self.kinds[kind as usize]
    }
}

/// Totals in tiles, per kind.
#[derive(Default)]
struct Tally([u32; 6]);

impl Tally {
    fn add(&mut self, kind: Kind, tiles: u32) {
        self.0[kind as usize] += tiles;
    }

    fn get(&self, kind: Kind) -> u32 {
        self.0[kind as usize]
    }

    fn total(&self) -> u32 {
        self.0.iter().sum()
    }

    fn percent(&self) -> f64 {
        let halves: u32 = Kind::ALL.iter().map(|&k| self.get(k) * k.halves()).sum();
        if self.total() == 0 {
            0.0
        } else {
            f64::from(halves) * 50.0 / f64::from(self.total())
        }
    }
}

const WIDTH: u32 = 880;
const PAD: u32 = 16;
const LABEL_WIDTH: u32 = 210;
const TILE: u32 = 14;
const GAP: u32 = 3;
const ROW_GAP: u32 = 10;
const FONT: &str = "-apple-system,BlinkMacSystemFont,'Segoe UI',Helvetica,Arial,sans-serif";

pub fn run(root: &Path, args: Vec<String>) -> Result<()> {
    let check = match args.as_slice() {
        [] => false,
        [flag] if flag == "--check" => true,
        _ => bail!("usage: cargo xtask progress [--check]"),
    };
    let source = fs::read_to_string(root.join(DATA)).with_context(|| format!("reading {DATA}"))?;
    let data: Data = toml::from_str(&source).with_context(|| format!("parsing {DATA}"))?;
    let readme_path = root.join(README);
    let readme = fs::read_to_string(&readme_path)?;

    let outputs = [
        ("docs/progress-dark.svg".to_owned(), svg(&data, &DARK)?),
        ("docs/progress-light.svg".to_owned(), svg(&data, &LIGHT)?),
        (README.to_owned(), splice_readme(&readme, &table(&data)?)?),
    ];
    let mut stale = Vec::new();
    for (path, content) in &outputs {
        let full = root.join(path);
        if fs::read_to_string(&full).ok().as_deref() == Some(content.as_str()) {
            continue;
        }
        if check {
            stale.push(path.as_str());
        } else {
            fs::write(&full, content).with_context(|| format!("writing {path}"))?;
            println!("wrote {path}");
        }
    }
    if !stale.is_empty() {
        bail!(
            "out of date with {DATA}: {}; run `cargo xtask progress`",
            stale.join(", ")
        );
    }
    Ok(())
}

fn tiles_of(area: &Area) -> Result<Vec<(Kind, &Item)>> {
    let mut tiles = Vec::new();
    for item in &area.items {
        let kind = Kind::of(item)?;
        tiles.extend((0..item.weight).map(|_| (kind, item)));
    }
    // Stable, so items keep their file order within a kind.
    tiles.sort_by_key(|(kind, _)| *kind);
    Ok(tiles)
}

fn tally(tiles: &[(Kind, &Item)]) -> Tally {
    let mut tally = Tally::default();
    for (kind, _) in tiles {
        tally.add(*kind, 1);
    }
    tally
}

fn svg(data: &Data, palette: &Palette) -> Result<String> {
    let per_row = (WIDTH - PAD - LABEL_WIDTH - PAD + GAP) / (TILE + GAP);
    let mut total = Tally::default();
    let mut rows = Vec::new();
    for area in &data.area {
        let tiles = tiles_of(area)?;
        let area_tally = tally(&tiles);
        for kind in Kind::ALL {
            total.add(kind, area_tally.get(kind));
        }
        rows.push((area, tiles, area_tally));
    }

    let mut body = String::new();
    let mut y = PAD;

    // Header.
    let planned: u32 = Kind::ALL
        .iter()
        .filter(|k| k.planned())
        .map(|&k| total.get(k))
        .sum();
    writeln!(
        body,
        r#"<text x="{PAD}" y="{}" font-size="20" font-weight="600" fill="{}">Intelicraft: {:.1}% done</text>"#,
        y + 18,
        palette.text,
        total.percent()
    )?;
    writeln!(
        body,
        r#"<text x="{}" y="{}" font-size="13" fill="{}" text-anchor="end">{} of {} work units done or partial · {} planned</text>"#,
        WIDTH - PAD,
        y + 17,
        palette.dim,
        total.get(Kind::Done) + total.get(Kind::Partial),
        total.total(),
        planned
    )?;
    y += 32;

    // Stacked bar of the whole.
    let bar_width = f64::from(WIDTH - 2 * PAD);
    let mut x = f64::from(PAD);
    writeln!(body, r#"<g><title>All work, by status</title>"#)?;
    for kind in Kind::ALL {
        let w = bar_width * f64::from(total.get(kind)) / f64::from(total.total().max(1));
        if w > 0.0 {
            writeln!(
                body,
                r#"<rect x="{x:.2}" y="{y}" width="{w:.2}" height="10" fill="{}"{}/>"#,
                palette.color(kind),
                if kind.planned() {
                    r#" fill-opacity="0.45""#
                } else {
                    ""
                }
            )?;
        }
        x += w;
    }
    writeln!(body, "</g>")?;
    y += 24;

    // Legend: only the kinds that have tiles, so a finished milestone drops
    // out.
    let mut x = PAD;
    for kind in Kind::ALL.into_iter().filter(|&kind| total.get(kind) > 0) {
        body.push_str(&tile(x, y, kind, palette));
        let label = format!("{} ({})", kind.label(), total.get(kind));
        writeln!(
            body,
            r#"<text x="{}" y="{}" font-size="12" fill="{}">{}</text>"#,
            x + TILE + 5,
            y + 11,
            palette.dim,
            escape(&label)
        )?;
        x += TILE + 5 + (6.3 * label.len() as f64) as u32 + 16;
    }
    y += TILE + 18;

    // One row of tiles per area.
    for (area, tiles, area_tally) in &rows {
        writeln!(
            body,
            r#"<text x="{PAD}" y="{}" font-size="13" fill="{}">{}</text>"#,
            y + 11,
            palette.text,
            escape(&area.name)
        )?;
        writeln!(
            body,
            r#"<text x="{}" y="{}" font-size="12" fill="{}" text-anchor="end">{:.0}%</text>"#,
            PAD + LABEL_WIDTH - 12,
            y + 11,
            palette.dim,
            area_tally.percent()
        )?;
        let mut index = 0u32;
        let mut i = 0;
        while i < tiles.len() {
            // One group per item, so hovering any of its tiles names it.
            let (kind, item) = tiles[i];
            let title = match &item.milestone {
                Some(milestone) if kind.planned() => format!("{}: planned, {milestone}", item.name),
                _ => format!("{}: {}", item.name, kind.label().to_lowercase()),
            };
            writeln!(body, "<g><title>{}</title>", escape(&title))?;
            while i < tiles.len() && std::ptr::eq(tiles[i].1, item) {
                let tx = PAD + LABEL_WIDTH + (index % per_row) * (TILE + GAP);
                let ty = y + (index / per_row) * (TILE + GAP);
                body.push_str(&tile(tx, ty, kind, palette));
                index += 1;
                i += 1;
            }
            writeln!(body, "</g>")?;
        }
        let lines = index.div_ceil(per_row).max(1);
        y += lines * (TILE + GAP) - GAP + ROW_GAP;
    }

    y += PAD - ROW_GAP;
    writeln!(
        body,
        r#"<text x="{}" y="{}" font-size="11" fill="{}" text-anchor="end">Generated from docs/progress.toml by cargo xtask progress</text>"#,
        WIDTH - PAD,
        y + 4,
        palette.dim
    )?;
    y += PAD;

    Ok(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{WIDTH}\" height=\"{y}\" viewBox=\"0 0 {WIDTH} {y}\" font-family=\"{FONT}\">\n\
         <rect width=\"{WIDTH}\" height=\"{y}\" rx=\"6\" fill=\"{}\"/>\n{body}</svg>\n",
        palette.background
    ))
}

fn tile(x: u32, y: u32, kind: Kind, palette: &Palette) -> String {
    let color = palette.color(kind);
    if kind.planned() {
        // Planned work is an outline: not built yet.
        format!(
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"2\" fill=\"{color}\" fill-opacity=\"0.18\" stroke=\"{color}\" stroke-width=\"1\"/>\n",
            f64::from(x) + 0.5,
            f64::from(y) + 0.5,
            TILE - 1,
            TILE - 1
        )
    } else {
        format!(
            "<rect x=\"{x}\" y=\"{y}\" width=\"{TILE}\" height=\"{TILE}\" rx=\"2\" fill=\"{color}\"/>\n"
        )
    }
}

fn table(data: &Data) -> Result<String> {
    let mut out = String::from(
        "| Area | Done | Partial | Stub | Planned | Progress |\n| --- | ---: | ---: | ---: | ---: | ---: |\n",
    );
    let mut total = Tally::default();
    for area in &data.area {
        let t = tally(&tiles_of(area)?);
        for kind in Kind::ALL {
            total.add(kind, t.get(kind));
        }
        out.push_str(&row(&area.name, &t));
    }
    out.push_str(&row("**All**", &total));
    Ok(out)
}

fn row(name: &str, t: &Tally) -> String {
    let planned = t.get(Kind::M5) + t.get(Kind::M6) + t.get(Kind::Later);
    format!(
        "| {name} | {} | {} | {} | {planned} | {:.0}% |\n",
        t.get(Kind::Done),
        t.get(Kind::Partial),
        t.get(Kind::Stub),
        t.percent()
    )
}

fn splice_readme(readme: &str, table: &str) -> Result<String> {
    let (Some(start), Some(end)) = (readme.find(START), readme.find(END)) else {
        bail!("{README} lacks the {START} and {END} markers");
    };
    let head = &readme[..start + START.len()];
    Ok(format!("{head}\n{table}{}", &readme[end..]))
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
