use crate::{
    components::{navbar::Navbar, icons::{IconChevronUp, IconChevronDown}},
    db,
    i18n::{t, Lang},
    settings::Settings,
    types::{Debate, SPEAKER_ORDER},
    Route,
};
use dioxus::prelude::*;
use dioxus::desktop::{use_window, Config, WindowBuilder};

#[derive(Clone, PartialEq)]
enum ViewMode {
    Cards,
    Table,
    Placement,
}

#[derive(Clone, PartialEq)]
struct GroupPlacement {
    id: &'static str,
    placement: usize,
    points: f32,
    notes: String,
}

fn default_placements() -> Vec<GroupPlacement> {
    vec![
        GroupPlacement {
            id: "OG",
            placement: 1,
            points: 3.0,
            notes: String::new(),
        },
        GroupPlacement {
            id: "OO",
            placement: 2,
            points: 2.0,
            notes: String::new(),
        },
        GroupPlacement {
            id: "CG",
            placement: 3,
            points: 1.0,
            notes: String::new(),
        },
        GroupPlacement {
            id: "CO",
            placement: 4,
            points: 0.0,
            notes: String::new(),
        },
    ]
}

fn placement_color(p: usize) -> &'static str {
    match p {
        1 => "#FFD700",
        2 => "#C0C0C0",
        3 => "#CD7F32",
        _ => "#E5E5E5",
    }
}

fn push_char(out: &mut String, c: char, line_start: &mut bool) {
    match c {
        '\n' => {
            out.push_str("<br>");
            *line_start = true;
            return;
        }
        '\t' => {
            out.push_str("&nbsp;&nbsp;&nbsp;&nbsp;");
            return;
        }
        ' ' if *line_start => {
            out.push_str("&nbsp;");
            return;
        }
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        _ => out.push(c),
    }
    *line_start = false;
}

/// Convert user text to HTML: `*red*` and `$blue$` become highlights, the rest is escaped.
fn format_text(s: &str) -> String {
    let mut out = String::new();
    let mut line_start = true;
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        let color = match c {
            '*' => "var(--highlight-red, red)",
            '$' => "var(--highlight-blue, blue)",
            _ => {
                push_char(&mut out, c, &mut line_start);
                continue;
            }
        };
        // A `$` right before a digit is a price ("$5 to $10"), not a closing marker
        let close = rest.match_indices(c).map(|(i, _)| i).find(|&i| {
            c != '$' || !rest[i + 1..].starts_with(|n: char| n.is_ascii_digit())
        });
        let Some(end) = close else {
            push_char(&mut out, c, &mut line_start); // unmatched: show it as typed
            continue;
        };
        out.push_str(&format!("<strong style=\"color: {color};\">"));
        line_start = false;
        for ch in rest[..end].chars() {
            push_char(&mut out, ch, &mut line_start);
        }
        out.push_str("</strong>");
        rest = &rest[end + 1..];
    }
    out
}

#[component]
pub fn Home() -> Element {
    home_inner(None)
}

#[component]
pub fn HomeWithId(id: String) -> Element {
    home_inner(Some(id))
}

fn home_inner(param_id: Option<String>) -> Element {
    let lang_ctx = use_context::<Lang>();
    let lang = lang_ctx.0.read().clone();
    let settings = use_context::<Signal<Settings>>();
    let nav = navigator();

    let mut debates = use_signal(|| db::get_debates());
    let mut selected_id = use_signal(|| param_id);
    let mut view_mode = use_signal(|| ViewMode::Cards);
    let mut placements = use_signal(|| default_placements());
    let mut dropdown_open = use_signal(|| false);
    let desktop = use_window();

    let sync_version = use_context::<Signal<u32>>();
    let mut last_sync = use_signal(|| *sync_version.peek());
    use_effect(move || {
        let v = *sync_version.read();
        *debates.write() = db::get_debates();
        if v != *last_sync.read() {
            *last_sync.write() = v;
            *selected_id.write() = None;
        }
    });

    let debate = use_memo(move || {
        selected_id
            .read()
            .as_ref()
            .and_then(|id| db::get_debate(id))
    });

    rsx! {
        Navbar { in_speech: false, debate_id: None }
        div { class: "page",
            h1 {
                {
                    debate
                        .read()
                        .as_ref()
                        .map(|d| d.motion.clone())
                        .unwrap_or_else(|| t(&lang, "home.select_motion").to_string())
                }
                if debate.read().as_ref().map(|d| !d.infoslide.is_empty()).unwrap_or(false) {
                    button {
                        class: "infoslide-btn",
                        onclick: move |_| {
                            if let Some(d) = debate.read().as_ref() {
                                let text = d.infoslide.clone();
                                let s = settings.read();
                                let theme = s.theme.clone();
                                let font_size = s.font_size.clone();
                                desktop.new_window(
                                    VirtualDom::new_with_props(InfoslideWindow, InfoslideWindowProps { text, theme, font_size }),
                                    Config::new().with_window(
                                        WindowBuilder::new()
                                            .with_title("Info Slide")
                                            .with_inner_size(dioxus::desktop::tao::dpi::LogicalSize::new(600.0, 400.0))
                                    ),
                                );
                            }
                        },
                        {t(&lang, "home.infoslide")}
                    }
                }
            }

            div { class: "motion-select-wrapper",
                div {
                    class: if *dropdown_open.read() { "motion-trigger open" } else { "motion-trigger" },
                    onclick: move |_| { let v = *dropdown_open.read(); *dropdown_open.write() = !v; },
                    span {
                        {
                            debates.read().iter()
                                .find(|(id, _)| selected_id.read().as_deref() == Some(id.as_str()))
                                .map(|(_, m)| m.clone())
                                .unwrap_or_else(|| t(&lang, "home.select_motion").to_string())
                        }
                    }
                    span { class: "motion-trigger-arrow", "▾" }
                }
                if *dropdown_open.read() {
                    div { class: "motion-list",
                        for (id , motion) in debates.read().iter() {
                            div {
                                class: if selected_id.read().as_deref() == Some(id.as_str()) { "motion-list-item selected" } else { "motion-list-item" },
                                onclick: {
                                    let id = id.clone();
                                    move |_| {
                                        *selected_id.write() = Some(id.clone());
                                        *placements.write() = default_placements();
                                        *dropdown_open.write() = false;
                                    }
                                },
                                "{motion}"
                            }
                        }
                    }
                }
            }

            if selected_id.read().is_some() {
                button {
                    onclick: move |_| {
                        if let Some(id) = selected_id.read().clone() {
                            db::delete_debate(&id);
                            *debates.write() = db::get_debates();
                        }
                        *selected_id.write() = None;
                    },
                    {t(&lang, "home.delete_motion")}
                }
                span { style: "display:inline-block;width:8px;" }
                button {
                    onclick: move |_| {
                        if let Some(id) = selected_id.read().clone() {
                            nav.push(Route::SpeechRoute { speaker: "PM".to_string(), id });
                        }
                    },
                    {t(&lang, "home.edit_motion")}
                }
            }

            if let Some(d) = debate.read().clone() {
                div { class: "view-toggle",
                    button {
                        class: if *view_mode.read() == ViewMode::Cards { "view-toggle-button active" } else { "view-toggle-button" },
                        onclick: move |_| *view_mode.write() = ViewMode::Cards,
                        {t(&lang, "home.card_view")}
                    }
                    button {
                        class: if *view_mode.read() == ViewMode::Table { "view-toggle-button active" } else { "view-toggle-button" },
                        onclick: move |_| *view_mode.write() = ViewMode::Table,
                        {t(&lang, "home.table_view")}
                    }
                    button {
                        class: if *view_mode.read() == ViewMode::Placement { "view-toggle-button active" } else { "view-toggle-button" },
                        onclick: move |_| *view_mode.write() = ViewMode::Placement,
                        {t(&lang, "home.placement_view")}
                    }
                }

                div { class: "content-layout",
                    match *view_mode.read() {
                        ViewMode::Cards => rsx! {
                            CardsView {
                                debate: d.clone(),
                                lang: lang.clone(),
                                settings: settings.read().clone(),
                            }
                        },
                        ViewMode::Table => rsx! {
                            TableView {
                                debate: d.clone(),
                                lang: lang.clone(),
                                settings: settings.read().clone(),
                            }
                        },
                        ViewMode::Placement => rsx! {
                            PlacementView { debate: d.clone(), lang: lang.clone(), placements }
                        },
                    }
                }
            }
        }
    }
}

// ── Cards View ────────────────────────────────────────────────────────────────

#[component]
fn CardsView(debate: Debate, lang: String, settings: Settings) -> Element {
    let groups: &[(&str, &[&str])] = &[
        ("home.og", &["PM", "DPM"]),
        ("home.oo", &["LO", "DLO"]),
        ("home.cg", &["MG", "GW"]),
        ("home.co", &["MO", "OW"]),
    ];

    rsx! {
        div { class: "container",
            for (group_key , roles) in groups {
                div { class: "group",
                    h2 { {t(&lang, group_key)} }
                    for role in *roles {
                        {
                            let sp = debate.get_speech(role);
                            let role_label = t(&lang, &format!("home.{}", role.to_lowercase()));
                            let title = format!("{role_label} - {}", sp.speaker);
                            let speech_html = format_text(&sp.speech);
                            let rebuttal_html = format_text(&sp.rebuttal);
                            let poi_html = format_text(&sp.poi);
                            let show_rebuttal = *role != "PM" && settings.include_rebuttal
                                && !sp.rebuttal.is_empty();
                            let show_poi = settings.include_poi;
                            rsx! {
                                div { class: "speaker-card",
                                    h3 { "{title}" }
                                    h4 { {t(&lang, "home.arguments")} }
                                    p { dangerous_inner_html: "{speech_html}" }
                                    if show_rebuttal {
                                        h4 { {t(&lang, "home.rebuttal")} }
                                        p { dangerous_inner_html: "{rebuttal_html}" }
                                    }
                                    if show_poi {
                                        h4 { {t(&lang, "home.poi")} }
                                        p { dangerous_inner_html: "{poi_html}" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ── Table View ────────────────────────────────────────────────────────────────

#[component]
fn TableView(debate: Debate, lang: String, settings: Settings) -> Element {
    rsx! {
        div { class: "comparison-table-container",
            h2 { {t(&lang, "home.comparison")} }
            div { class: "table-wrapper",
                table { class: "comparison-table",
                    thead {
                        tr {
                            th { {t(&lang, "home.speaker")} }
                            th { {t(&lang, "home.team")} }
                            th { {t(&lang, "home.arguments")} }
                            if settings.include_rebuttal {
                                th { {t(&lang, "home.rebuttal")} }
                            }
                            if settings.include_poi {
                                th { {t(&lang, "home.poi")} }
                            }
                        }
                    }
                    tbody {
                        for role in SPEAKER_ORDER {
                            {
                                let sp = debate.get_speech(role);
                                let is_gov = ["PM", "DPM", "MG", "GW"].contains(role);
                                let team = if is_gov {
                                    t(&lang, "home.government")
                                } else {
                                    t(&lang, "home.opposition")
                                };
                                let row_class = if is_gov { "government" } else { "opposition" };
                                let role_label = t(&lang, &format!("home.{}", role.to_lowercase()));
                                let speech_html = format_text(&sp.speech);
                                let rebuttal_html = format_text(&sp.rebuttal);
                                let poi_html = format_text(&sp.poi);
                                let speaker_name = sp.speaker.clone();
                                let inc_rebuttal = settings.include_rebuttal;
                                let inc_poi = settings.include_poi;
                                let is_pm = *role == "PM";
                                rsx! {
                                    tr { class: "{row_class}",
                                        td {
                                            div { class: "speaker-title", "{role_label}" }
                                            div { class: "speaker-name", "{speaker_name}" }
                                        }
                                        td { "{team}" }
                                        td { class: "content-cell",
                                            div { class: "content-text", dangerous_inner_html: "{speech_html}" }
                                        }
                                        if inc_rebuttal {
                                            td { class: "content-cell",
                                                if is_pm {
                                                    "—"
                                                } else {
                                                    div {
                                                        class: "content-text",
                                                        dangerous_inner_html: "{rebuttal_html}",
                                                    }
                                                }
                                            }
                                        }
                                        if inc_poi {
                                            td { class: "content-cell",
                                                div { class: "content-text", dangerous_inner_html: "{poi_html}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ── Placement View ────────────────────────────────────────────────────────────

#[component]
fn PlacementView(
    debate: Debate,
    lang: String,
    mut placements: Signal<Vec<GroupPlacement>>,
) -> Element {
    let sorted = use_memo(move || {
        let mut p = placements.read().clone();
        p.sort_by_key(|g| g.placement);
        p
    });

    rsx! {
        div { class: "placement-table-container",
            h2 { {t(&lang, "home.placement_table")} }
            table { class: "placement-table",
                thead {
                    tr {
                        th { {t(&lang, "home.placement")} }
                        th { {t(&lang, "home.group")} }
                        th { {t(&lang, "home.speakers")} }
                        th { {t(&lang, "home.points")} }
                        th { {t(&lang, "home.notes")} }
                        th { {t(&lang, "home.actions")} }
                    }
                }
                tbody {
                    for g in sorted.read().iter() {
                        {
                            let gid = g.id;
                            let color = placement_color(g.placement);
                            let group_name = t(&lang, &format!("home.{}", gid.to_lowercase())).to_string();
                            let speakers: Vec<(String, String)> = match gid {
                                "OG" => {
                                    vec![
                                        ("PM".into(), debate.pm.speaker.clone()),
                                        ("DPM".into(), debate.dpm.speaker.clone()),
                                    ]
                                }
                                "OO" => {
                                    vec![
                                        ("LO".into(), debate.lo.speaker.clone()),
                                        ("DLO".into(), debate.dlo.speaker.clone()),
                                    ]
                                }
                                "CG" => {
                                    vec![
                                        ("MG".into(), debate.mg.speaker.clone()),
                                        ("GW".into(), debate.gw.speaker.clone()),
                                    ]
                                }
                                _ => {
                                    vec![
                                        ("MO".into(), debate.mo.speaker.clone()),
                                        ("OW".into(), debate.ow.speaker.clone()),
                                    ]
                                }
                            };
                            let pts = g.points;
                            let notes = g.notes.clone();
                            let placement = g.placement;
                            rsx! {
                                tr { style: "background-color: {color}20",
                                    td { "{placement}" }
                                    td { "{group_name}" }
                                    td {
                                        for (role , name) in &speakers {
                                            div {
                                                span { "{role}: " }
                                                span { "{name}" }
                                            }
                                        }
                                    }
                                    td {
                                        input {
                                            r#type: "number",
                                            value: "{pts}",
                                            min: "0",
                                            max: "100",
                                            step: "0.5",
                                            oninput: move |e| {
                                                if let Ok(v) = e.value().parse::<f32>() {
                                                    if let Some(g) = placements.write().iter_mut().find(|g| g.id == gid) {
                                                        g.points = v;
                                                    }
                                                }
                                            },
                                        }
                                    }
                                    td {
                                        textarea {
                                            value: "{notes}",
                                            rows: "2",
                                            oninput: move |e| {
                                                if let Some(g) = placements.write().iter_mut().find(|g| g.id == gid) {
                                                    g.notes = e.value();
                                                }
                                            },
                                        }
                                    }
                                    td {
                                        button {
                                            disabled: placement == 1,
                                            onclick: move |_| {
                                                let cur = placements
                                                    .read()
                                                    .iter()
                                                    .find(|g| g.id == gid)
                                                    .map(|g| g.placement)
                                                    .unwrap_or(1);
                                                let new_p = cur.saturating_sub(1).max(1);
                                                if new_p != cur {
                                                    let mut p = placements.write();
                                                    if let Some(other) = p
                                                        .iter_mut()
                                                        .find(|g| g.id != gid && g.placement == new_p)
                                                    {
                                                        other.placement = cur;
                                                    }
                                                    if let Some(g) = p.iter_mut().find(|g| g.id == gid) {
                                                        g.placement = new_p;
                                                    }
                                                }
                                            },
                                            IconChevronUp {}
                                        }
                                        button {
                                            disabled: placement == 4,
                                            onclick: move |_| {
                                                let cur = placements
                                                    .read()
                                                    .iter()
                                                    .find(|g| g.id == gid)
                                                    .map(|g| g.placement)
                                                    .unwrap_or(4);
                                                let new_p = (cur + 1).min(4);
                                                if new_p != cur {
                                                    let mut p = placements.write();
                                                    if let Some(other) = p
                                                        .iter_mut()
                                                        .find(|g| g.id != gid && g.placement == new_p)
                                                    {
                                                        other.placement = cur;
                                                    }
                                                    if let Some(g) = p.iter_mut().find(|g| g.id == gid) {
                                                        g.placement = new_p;
                                                    }
                                                }
                                            },
                                            IconChevronDown {}
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ── Infoslide popup window ────────────────────────────────────────────────────

const MAIN_CSS: Asset = asset!("/assets/main.css");

#[component]
fn InfoslideWindow(text: String, theme: String, font_size: String) -> Element {
    let html = format_text(&text);
    use_effect(move || {
        let _ = document::eval(&format!(
            "document.documentElement.setAttribute('data-theme','{theme}');
             document.documentElement.setAttribute('data-font-size','{font_size}');"
        ));
    });
    rsx! {
        document::Link { rel: "stylesheet", href: MAIN_CSS }
        div { class: "page",
            p { dangerous_inner_html: "{html}" }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::format_text;

    #[test]
    fn highlights_matched_markers() {
        assert_eq!(format_text("*א*"), "<strong style=\"color: var(--highlight-red, red);\">א</strong>");
        assert_eq!(format_text("$a\nb$"), "<strong style=\"color: var(--highlight-blue, blue);\">a<br>b</strong>");
    }

    #[test]
    fn keeps_plain_text_literal() {
        assert_eq!(format_text("costs $5 million"), "costs $5 million");
        assert_eq!(format_text("from $5 to $10"), "from $5 to $10");
        assert_eq!(format_text("5 * 3"), "5 * 3");
        assert_eq!(format_text("a < b & <img>"), "a &lt; b &amp; &lt;img&gt;");
    }
}
