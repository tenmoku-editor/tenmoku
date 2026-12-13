//! ```` ```mermaid ```` fences drawn as diagrams: the source to SVG through
//! merman, in the preview's colours, and the SVG to an image through GPUI's
//! SVG renderer, off the main thread, as local images are.
//!
//! merman, and the MPL-2.0 CSS parser it needs, are built only with the
//! `mermaid` feature, which is off by default. Without it a Mermaid fence
//! is drawn as code, as any other.

use gpui::{Div, ParentElement as _, SharedString, Styled as _, div};

use crate::MarkdownStyle;

#[cfg(feature = "mermaid")]
pub use engine::{DiagramError, mermaid_svg};
#[cfg(feature = "mermaid")]
#[doc(hidden)]
pub use engine::{DiagramLoader, DiagramSource};
#[cfg(feature = "mermaid")]
pub(crate) use engine::{forget, render};
#[cfg(not(feature = "mermaid"))]
pub(crate) type DiagramSource = std::convert::Infallible;

#[cfg(feature = "mermaid")]
use std::collections::HashMap;

/// How many views draw each diagram, so one view's change of document
/// or style doesn't drop what another still waits on or shows.
#[cfg(feature = "mermaid")]
#[derive(Default)]
struct Holders(HashMap<DiagramSource, usize>);

#[cfg(feature = "mermaid")]
impl gpui::Global for Holders {}

/// Records that a view draws `source`.
#[cfg(feature = "mermaid")]
pub(crate) fn hold(source: &DiagramSource, cx: &mut gpui::App) {
    *cx.default_global::<Holders>()
        .0
        .entry(source.clone())
        .or_default() += 1;
}

/// Records that a view no longer draws `source`, dropping its image from
/// GPUI's cache, cancelling a load under way, once no view does.
#[cfg(feature = "mermaid")]
pub(crate) fn release(source: &DiagramSource, cx: &mut gpui::App) {
    let holders = &mut cx.default_global::<Holders>().0;
    let Some(count) = holders.get_mut(source) else {
        return;
    };
    *count -= 1;
    if *count == 0 {
        holders.remove(source);
        forget(source, cx);
    }
}

/// How many diagrams views hold, for tests of the release.
#[doc(hidden)]
#[cfg(feature = "mermaid")]
pub fn held_diagrams(cx: &gpui::App) -> usize {
    cx.try_global::<Holders>()
        .map_or(0, |holders| holders.0.len())
}

/// Records that a view draws `source`: there are none without the `mermaid`
/// feature.
#[cfg(not(feature = "mermaid"))]
pub(crate) fn hold(source: &DiagramSource, _: &mut gpui::App) {
    match *source {}
}

/// Records that a view no longer draws `source`: there are none without the
/// `mermaid` feature.
#[cfg(not(feature = "mermaid"))]
pub(crate) fn release(source: &DiagramSource, _: &mut gpui::App) {
    match *source {}
}

/// The Mermaid fence `code` as code: without the `mermaid` feature,
/// diagrams aren't drawn.
#[cfg(not(feature = "mermaid"))]
pub(crate) fn render(_code: &str, _cx: &mut crate::view::RenderCx) -> Drawn {
    Drawn::Code
}

/// Whether a fence's info string names Mermaid: its first word, in any
/// case. Not by fe-syntax language, which needs the grammar installed.
pub(crate) fn is_mermaid(info: &str) -> bool {
    (info.split_whitespace().next()).is_some_and(|word| word.eq_ignore_ascii_case("mermaid"))
}

/// How a Mermaid fence is drawn this frame.
#[cfg_attr(
    not(feature = "mermaid"),
    expect(dead_code, reason = "only the feature draws diagrams")
)]
pub(crate) enum Drawn {
    /// As code: while it loads, or always when the `mermaid` feature is
    /// off.
    Code,
    /// The diagram in a code block's box, for the caller to give its
    /// `debug_selector`.
    Diagram(Box<Div>),
    /// As code, with this note under it.
    Failed(SharedString),
}

/// The note under a fence that isn't drawn as a diagram, saying why, one
/// muted line.
pub(crate) fn note(why: SharedString, style: &MarkdownStyle) -> Div {
    div()
        .text_color(style.muted)
        .text_size(style.text_size * 0.875)
        .whitespace_nowrap()
        .overflow_hidden()
        .text_ellipsis()
        .child(why)
}

/// merman: Mermaid source to SVG, and the SVG to an image.
#[cfg(feature = "mermaid")]
mod engine {
    use std::{
        borrow::Cow,
        panic::{AssertUnwindSafe, catch_unwind},
        sync::Arc,
        time::Duration,
    };

    use gpui::{
        App, Asset, Hsla, ObjectFit, ParentElement as _, RenderImage, SMOOTH_SVG_SCALE_FACTOR,
        SharedString, Styled as _, StyledImage as _, div, hsla, img, px,
    };
    use kiln_l10n::{tr, verbatim};
    use merman::{
        MermaidEngine, OperationControl, RenderError, RenderOutput, RenderRequest, Renderer,
        SourcePresentationConfig, SvgEnvironment, SvgRequest,
        svg::{RenderResourcePolicy, ResourceLimitId, SvgPipeline},
    };

    use super::Drawn;
    use crate::{MarkdownStyle, view::RenderCx};

    /// The longest source drawn; a longer one is refused before merman reads it.
    const MAX_SOURCE_BYTES: usize = 64 * 1024;
    /// How long merman may take over one diagram.
    const DEADLINE: Duration = Duration::from_secs(2);
    /// The largest SVG merman may write for one diagram.
    const MAX_SVG_BYTES: usize = 4 * 1024 * 1024;
    /// The diagrams' text: a family GPUI's SVG renderer always resolves. It
    /// reads system fonts and its asset source's, not the fonts the app hands
    /// its text system, so the bundled UI family isn't among them.
    const FONT_FAMILY: &str = "sans-serif";
    /// The series' hues, in degrees round from the accent's: pie slices,
    /// branches, sections and actors take them in turn, so neighbours are far
    /// apart. Mermaid has twelve of the first and eight of the second.
    const SERIES_HUES: [f32; 12] = [
        0., 150., 270., 60., 210., 330., 30., 180., 300., 90., 240., 120.,
    ];
    /// How much of a series colour is in its wash over the background: enough
    /// to tell washes apart, little enough for the text on one to read.
    const WASH: f32 = 0.4;

    /// Why a Mermaid diagram isn't drawn.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum DiagramError {
        /// A diagram type merman knows but this build doesn't draw, such as
        /// `zenuml`: merman's name for it.
        Unsupported { kind: String },
        /// merman couldn't parse or draw it: the first line of its message.
        Failed(String),
        /// It took longer, or wrote more, than a diagram may.
        OverBudget,
        /// The source is over 64 KiB, so it wasn't read.
        TooLarge,
        /// merman panicked drawing it.
        Panicked,
    }

    impl DiagramError {
        /// The one-line note shown under the code.
        pub fn note(&self) -> SharedString {
            match self {
                DiagramError::Unsupported { kind } => {
                    tr!("markdown-view-diagram-unsupported", kind = kind.as_str())
                }
                DiagramError::Failed(reason) => {
                    tr!("markdown-view-diagram-failed", reason = reason.as_str())
                }
                DiagramError::OverBudget => tr!("markdown-view-diagram-over-budget"),
                DiagramError::TooLarge => tr!("markdown-view-diagram-too-large"),
                DiagramError::Panicked => tr!("markdown-view-diagram-panicked"),
            }
        }
    }

    /// What a diagram is drawn in, from a [`MarkdownStyle`], as `#rrggbb`.
    #[derive(Clone, Debug, PartialEq, Eq, Hash)]
    pub(crate) struct DiagramColours {
        background: String,
        foreground: String,
        border: String,
        /// Around nodes: `muted`, since `border` hardly shows on `fill`.
        outline: String,
        /// Behind nodes, actors and notes.
        fill: String,
        accent: String,
        /// A colour for each [`SERIES_HUES`]: lines, dots and branches.
        series: [String; SERIES_HUES.len()],
        /// `series` washed over the background, for text to read on.
        washes: [String; SERIES_HUES.len()],
        /// Critical tasks and the today line: red, and its wash.
        alert: String,
        alert_wash: String,
    }

    impl DiagramColours {
        fn new(style: &MarkdownStyle) -> Self {
            let on = |colour: Hsla| hex(colour, style.background);
            // Light on a dark theme and dark on a light one, as saturated as
            // the accent within what stays legible.
            let lightness = if is_dark(&on(style.background)) {
                0.7
            } else {
                0.35
            };
            let saturation = style.link.s.clamp(0.4, 0.65);
            let at = |turn: f32| hsla(turn.rem_euclid(1.), saturation, lightness, 1.);
            let series = SERIES_HUES.map(|degrees| at(style.link.h + degrees / 360.));
            let alert = at(0.);
            DiagramColours {
                background: on(style.background),
                foreground: on(style.foreground),
                border: on(style.border),
                outline: on(style.muted),
                fill: on(style.code_background),
                accent: on(style.link),
                series: series.map(on),
                washes: series.map(|colour| on(colour.opacity(WASH))),
                alert: on(alert),
                alert_wash: on(alert.opacity(WASH)),
            }
        }

        /// merman's site configuration: Mermaid's `base` theme with its
        /// `themeVariables` from these colours.
        fn site_config(&self) -> serde_json::Value {
            let DiagramColours {
                background,
                foreground,
                border,
                outline,
                fill,
                accent,
                ..
            } = self;
            let mut config = serde_json::json!({
                "theme": "base",
                "fontFamily": FONT_FAMILY,
                "themeVariables": {
                    "darkMode": is_dark(background),
                    "fontFamily": FONT_FAMILY,
                    "background": background,
                    "primaryColor": fill,
                    "primaryTextColor": foreground,
                    "primaryBorderColor": outline,
                    "secondaryColor": fill,
                    "secondaryTextColor": foreground,
                    "secondaryBorderColor": outline,
                    "tertiaryColor": background,
                    "tertiaryTextColor": foreground,
                    "tertiaryBorderColor": outline,
                    "mainBkg": fill,
                    "nodeBorder": outline,
                    "nodeTextColor": foreground,
                    "textColor": foreground,
                    "titleColor": foreground,
                    "lineColor": foreground,
                    "edgeLabelBackground": fill,
                    "clusterBkg": background,
                    "clusterBorder": border,
                    "actorBkg": fill,
                    "actorBorder": accent,
                    "actorTextColor": foreground,
                    "actorLineColor": border,
                    "signalColor": foreground,
                    "signalTextColor": foreground,
                    "labelBoxBkgColor": fill,
                    "labelBoxBorderColor": border,
                    "labelTextColor": foreground,
                    "loopTextColor": foreground,
                    "noteBkgColor": background,
                    "noteBorderColor": accent,
                    "noteTextColor": foreground,
                    "activationBkgColor": fill,
                    "activationBorderColor": border,
                    "sequenceNumberColor": background,
                },
            });
            if let Some(variables) = config["themeVariables"].as_object_mut() {
                variables.extend(self.type_variables());
            }
            config
        }

        /// The `themeVariables` that only some diagram types read, whose
        /// `base` theme defaults are fixed colours or shades of the fill, which
        /// don't tell slices, sections or branches apart.
        fn type_variables(&self) -> serde_json::Map<String, serde_json::Value> {
            let DiagramColours {
                background,
                foreground,
                border,
                outline,
                fill,
                accent,
                series,
                washes,
                alert,
                alert_wash,
            } = self;
            let mut variables = serde_json::Map::new();
            let mut set = |name: &str, value: &str| {
                variables.insert(name.to_owned(), value.into());
            };
            // `name` numbered, as Mermaid names a series' variables.
            let nth = |name: &str, n: usize| [name, &n.to_string()].concat();
            for (n, (strong, wash)) in series.iter().zip(washes).enumerate() {
                // Pie slices, counted from one.
                set(&nth("pie", n + 1), wash);
                // Mind map and timeline sections.
                set(&nth("cScale", n), wash);
                set(&nth("cScaleLabel", n), foreground);
                set(&nth("cScaleInv", n), strong);
                set(&nth("cScalePeer", n), strong);
            }
            for (n, (strong, wash)) in series.iter().zip(washes).take(8).enumerate() {
                // Git branches, with their names on them. The mind map's root
                // is drawn as the first.
                set(&nth("git", n), strong);
                set(&nth("gitBranchLabel", n), background);
                set(&nth("gitInv", n), foreground);
                // Journey tasks and sections.
                set(&nth("fillType", n), wash);
            }
            // Journey actors, of which Mermaid colours six.
            for (n, strong) in series.iter().take(6).enumerate() {
                set(&nth("actor", n), strong);
            }
            // A journey's faces have dark grey features.
            let face = if is_dark(background) {
                foreground
            } else {
                background
            };
            for (name, value) in [
                // Pie.
                ("pieTitleTextColor", foreground.as_str()),
                ("pieSectionTextColor", foreground),
                ("pieLegendTextColor", foreground),
                ("pieStrokeColor", background),
                ("pieOuterStrokeColor", border),
                ("pieOpacity", "1"),
                // Gantt. The section bands are drawn faintly over the
                // background.
                ("sectionBkgColor", &series[0]),
                ("altSectionBkgColor", background),
                ("sectionBkgColor2", &series[1]),
                ("excludeBkgColor", fill),
                ("gridColor", border),
                ("todayLineColor", alert),
                ("vertLineColor", accent),
                ("taskBkgColor", &washes[0]),
                ("taskBorderColor", &series[0]),
                ("activeTaskBkgColor", &washes[1]),
                ("activeTaskBorderColor", &series[1]),
                ("doneTaskBkgColor", fill),
                ("doneTaskBorderColor", outline),
                ("critBkgColor", alert_wash),
                ("critBorderColor", alert),
                ("taskTextColor", foreground),
                ("taskTextLightColor", foreground),
                ("taskTextDarkColor", foreground),
                ("taskTextOutsideColor", foreground),
                ("taskTextClickableColor", accent),
                // Git commits and tags.
                ("commitLabelColor", foreground),
                ("commitLabelBackground", fill),
                ("tagLabelColor", foreground),
                ("tagLabelBackground", fill),
                ("tagLabelBorder", outline),
                // Journey.
                ("faceColor", face),
                // Entity attributes, in alternate rows.
                ("rowOdd", fill),
                ("rowEven", background),
            ] {
                set(name, value);
            }
            variables
        }
    }

    /// `colour` as `#rrggbb`, over `under` if it's translucent.
    fn hex(colour: Hsla, under: Hsla) -> String {
        let alpha = colour.a.clamp(0., 1.);
        let (top, under) = (gpui::Rgba::from(colour), gpui::Rgba::from(under));
        let byte = |top: f32, under: f32| {
            ((top * alpha + under * (1. - alpha)).clamp(0., 1.) * 255.).round() as u8
        };
        format!(
            "#{:02x}{:02x}{:02x}",
            byte(top.r, under.r),
            byte(top.g, under.g),
            byte(top.b, under.b),
        )
    }

    /// Whether `#rrggbb` is a dark colour.
    fn is_dark(hex: &str) -> bool {
        let channel = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).unwrap_or(0) as f32;
        let luma = 0.299 * channel(1) + 0.587 * channel(3) + 0.114 * channel(5);
        luma < 128.
    }

    /// Mermaid `code` as SVG in `style`'s colours: plain `<text>`, never a
    /// `<foreignObject>`, which GPUI's SVG renderer can't draw. Flowcharts and
    /// sequence, class, state, entity relationship, pie, Gantt, mind map, Git
    /// graph, journey and timeline diagrams are drawn; merman gets two seconds
    /// and 4 MiB of SVG, and a source over 64 KiB isn't read.
    pub fn mermaid_svg(code: &str, style: &MarkdownStyle) -> Result<String, DiagramError> {
        render_svg(code, &DiagramColours::new(style))
    }

    fn render_svg(code: &str, colours: &DiagramColours) -> Result<String, DiagramError> {
        if code.len() > MAX_SOURCE_BYTES {
            return Err(DiagramError::TooLarge);
        }
        catch_unwind(AssertUnwindSafe(|| render_unguarded(code, colours)))
            .unwrap_or(Err(DiagramError::Panicked))
    }

    fn render_unguarded(code: &str, colours: &DiagramColours) -> Result<String, DiagramError> {
        let site = SourcePresentationConfig::from_value(colours.site_config());
        let renderer =
            Renderer::new().with_presentation_engine(MermaidEngine::new().with_site_config(site));
        let resources = RenderResourcePolicy::interactive()
            .with_limit(ResourceLimitId::MaxSvgBytes, MAX_SVG_BYTES)
            .map_err(|err| DiagramError::Failed(first_line(&err.to_string())))?;
        let request = SvgRequest {
            environment: SvgEnvironment::deterministic().with_resource_policy(resources),
            pipeline: Some(SvgPipeline::resvg_safe()),
            ..SvgRequest::default()
        };
        let control = OperationControl::new().with_deadline(DEADLINE);
        match renderer.render(RenderRequest::svg(code, control, request)) {
            Ok(RenderOutput::Svg(Some(svg))) => Ok(repair(svg.svg())),
            Ok(_) => Err(DiagramError::Failed(first_line(
                &RenderError::NoDiagram.to_string(),
            ))),
            Err(err) => Err(classify(&err)),
        }
    }

    /// merman's SVG with what GPUI's SVG renderer would draw wrongly put
    /// right:
    ///
    /// - Where merman replaces an HTML label with text, it puts the text in a
    ///   viewport as wide as its own estimate of it, which is short of the
    ///   font GPUI draws it in, so class, state and entity labels would lose
    ///   their first and last letters. The viewports no longer clip.
    /// - Mermaid gives deep mind map branches a negative stroke width, which
    ///   a browser ignores and GPUI draws as no line. Those declarations are
    ///   dropped, leaving the width every branch has.
    /// - A Gantt chart's grid lines ask for the current colour, which is
    ///   black. Without that they take the grid's.
    ///
    /// Each repair reaches only where it belongs: the stroke width one the
    /// contents of a `<style>` element, the other two the attributes of the
    /// element they name. Text is left as merman wrote it, because a label
    /// may read `{stroke-width:-1}` because a diagram asked for it, and
    /// repairing the whole string emptied that label and deleted the markup
    /// up to the next `}` with it (T2219).
    fn repair(svg: &str) -> String {
        let mut repaired = String::with_capacity(svg.len());
        let mut rest = svg;
        while let Some(open) = rest.find('<') {
            let (text, tagged) = rest.split_at(open);
            repaired.push_str(text);
            let Some(end) = tagged.find('>') else {
                rest = tagged;
                break;
            };
            let (tag, after) = tagged.split_at(end + 1);
            repaired.push_str(&repair_attributes(tag));
            rest = after;
            if opens_style(tag) {
                let (css, after) = rest.split_at(rest.find(STYLE_END).unwrap_or(rest.len()));
                repaired.push_str(&empty_negative_widths(css));
                rest = after;
            }
        }
        repaired.push_str(rest);
        repaired
    }

    /// Where a `<style>` element's contents end.
    const STYLE_END: &str = "</style>";

    /// The element an opening `tag` names, or `""` for a closing tag or
    /// anything else that isn't one.
    fn element_of(tag: &str) -> &str {
        let named = tag.trim_start_matches('<');
        let end = named
            .find(|char: char| char.is_ascii_whitespace() || char == '>' || char == '/')
            .unwrap_or(named.len());
        &named[..end]
    }

    /// Whether `tag` opens a `<style>` element, whose contents are CSS rather
    /// than text.
    fn opens_style(tag: &str) -> bool {
        element_of(tag) == "style" && !tag.ends_with("/>")
    }

    /// One element's `tag`, with the two attributes GPUI's SVG renderer needs
    /// otherwise put right: a label's viewport no longer clips, and a grid
    /// line takes the grid's colour rather than the current one.
    fn repair_attributes(tag: &str) -> Cow<'_, str> {
        const VIEWPORT: &str = verbatim!(r#"preserveAspectRatio="none" style="overflow:"#);
        const GRID_LINE: &str = verbatim!(r#" stroke="currentColor""#);
        let mut tag = Cow::Borrowed(tag);
        let clipped = [VIEWPORT, "hidden;"].concat();
        if tag.contains(&clipped) {
            let showing = [VIEWPORT, "visible;"].concat();
            tag = Cow::Owned(tag.replace(&clipped, &showing));
        }
        if element_of(&tag) == "line" && tag.contains(GRID_LINE) {
            tag = Cow::Owned(tag.replace(GRID_LINE, ""));
        }
        tag
    }

    /// `css` without its declarations of a negative stroke width, leaving
    /// the width every line otherwise has. The rest of each rule stays.
    fn empty_negative_widths(css: &str) -> String {
        css.split_inclusive(['{', ';', '}'])
            .map(|piece| {
                let negative = piece.trim_start().starts_with("stroke-width:-");
                match piece.chars().last() {
                    Some(';') if negative => "",
                    // The brace still ends its rule.
                    Some('}') if negative => "}",
                    _ => piece,
                }
            })
            .collect()
    }

    /// What a merman error means for the note.
    fn classify(err: &RenderError) -> DiagramError {
        match err {
            RenderError::Cancelled(_) | RenderError::ResourceLimitExceeded(_) => {
                DiagramError::OverBudget
            }
            RenderError::Parse(diagnostic) if diagnostic.is_resource_limit() => {
                DiagramError::OverBudget
            }
            RenderError::Parse(diagnostic) => {
                let details = diagnostic.terminal_diagnostic_details();
                match details.diagram_type {
                    Some(kind) if details.code == "merman.parse.unsupported_diagram" => {
                        DiagramError::Unsupported { kind }
                    }
                    _ => DiagramError::Failed(first_line(&diagnostic.terminal_safe_message())),
                }
            }
            err => DiagramError::Failed(first_line(&err.to_string())),
        }
    }

    fn first_line(message: &str) -> String {
        message.lines().next().unwrap_or_default().trim().to_owned()
    }

    /// A diagram to draw: its source and what it's drawn in.
    #[derive(Clone, Debug, PartialEq, Eq, Hash)]
    #[doc(hidden)]
    pub struct DiagramSource {
        code: Arc<str>,
        colours: DiagramColours,
    }

    impl DiagramSource {
        /// The source of the fence `code` in `style`, for tests of GPUI's
        /// cache.
        #[doc(hidden)]
        pub fn new(code: &str, style: &MarkdownStyle) -> Self {
            Self {
                code: code.into(),
                colours: DiagramColours::new(style),
            }
        }
    }

    /// A drawn diagram, and how many of its pixels a logical pixel is.
    #[derive(Clone)]
    #[doc(hidden)]
    pub struct Diagram {
        image: Arc<RenderImage>,
        scale: f32,
    }

    /// Draws a [`DiagramSource`]: merman, then GPUI's SVG renderer, on the
    /// background executor. GPUI caches the result per source until
    /// [`crate::MarkdownView`] removes the ones it no longer draws.
    #[doc(hidden)]
    pub enum DiagramLoader {}

    impl Asset for DiagramLoader {
        type Source = DiagramSource;
        type Output = Result<Diagram, DiagramError>;

        fn load(
            source: Self::Source,
            cx: &mut App,
        ) -> impl Future<Output = Self::Output> + Send + 'static {
            let renderer = cx.svg_renderer();
            async move {
                let svg = render_svg(&source.code, &source.colours)?;
                let image = catch_unwind(AssertUnwindSafe(|| {
                    renderer.render_single_frame(svg.as_bytes(), 1.0)
                }))
                .map_err(|_| DiagramError::Panicked)?
                .map_err(|err| DiagramError::Failed(first_line(&err.to_string())))?;
                Ok(Diagram {
                    image,
                    // GPUI draws an SVG at this many pixels a point.
                    scale: SMOOTH_SVG_SCALE_FACTOR,
                })
            }
        }
    }

    /// The Mermaid fence `code` as a diagram in a code block's box, once
    /// drawn. It's recorded as drawn, so the view can drop the diagrams it no
    /// longer shows.
    pub(crate) fn render(code: &str, cx: &mut RenderCx) -> Drawn {
        let style = cx.style;
        let source = DiagramSource {
            code: code.into(),
            colours: DiagramColours::new(style),
        };
        let loaded = cx.window.use_asset::<DiagramLoader>(&source, cx.app);
        cx.tracked.borrow_mut().diagrams.push(source);
        match loaded {
            None => Drawn::Code,
            Some(Err(err)) => Drawn::Failed(err.note()),
            Some(Ok(diagram)) => {
                let size = diagram.image.size(0);
                let width = size.width.0 as f32 / diagram.scale;
                Drawn::Diagram(Box::new(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .rounded(px(4.))
                        .bg(style.code_background)
                        .p(style.code_padding)
                        .child(
                            img(diagram.image)
                                .w(px(width))
                                .max_w_full()
                                .object_fit(ObjectFit::ScaleDown),
                        ),
                ))
            }
        }
    }

    /// Drops `gone`'s image from GPUI's cache.
    pub(crate) fn forget(gone: &DiagramSource, cx: &mut App) {
        cx.remove_asset::<DiagramLoader>(gone);
    }
}
