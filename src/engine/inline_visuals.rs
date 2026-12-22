//! Teach the model only the reply formats relevant to the current request.
//! These are data in ordinary Markdown, never tool calls.
use super::contains_image_request;

pub(super) fn guide(out: &mut String, request: &str) {
    let text = request.to_lowercase();
    let words = |terms: &[&str]| {
        text.split(|c: char| !c.is_alphanumeric())
            .any(|s| terms.contains(&s))
    };
    let visual = words(&[
        "visual",
        "visuals",
        "visualize",
        "visualise",
        "infographic",
        "inline",
        "visualization",
    ]);
    let charts = words(&[
        "chart",
        "charts",
        "graph",
        "graphs",
        "plot",
        "plots",
        "trend",
        "trends",
        "histogram",
        "scatter",
        "dashboard",
    ]);
    let flow = words(&[
        "flowchart",
        "flowcharts",
        "diagram",
        "diagrams",
        "pipeline",
        "workflow",
        "flow",
        "architecture",
        "schematic",
    ]) || text.contains("production chain");
    let overview = words(&[
        "dashboard",
        "diagnostics",
        "meters",
        "progress",
        "scorecard",
        "stats",
        "statistics",
        "metrics",
    ]) || text.contains("device status")
        || text.contains("status report");
    let pictures = contains_image_request(request)
        || words(&[
            "portraits",
            "portrait",
            "gallery",
            "profiles",
            "illustrated",
            "bestiary",
            "characters",
        ]);
    let illustration = words(&[
        "schematic",
        "svg",
        "diagram",
        "diagrams",
        "illustrate",
        "puzzle",
        "illustration",
        "draw",
    ]);
    if !(visual || charts || flow || overview || pictures || illustration) {
        return;
    }
    out.push_str("\n\nInline visuals in final replies: When helpful, put a fenced spindle-visual block with one JSON object between paragraphs. Give each block a short title. Use real values, retain units and distinguish examples. Never invent measurements. Match the requested output format. These blocks are display only.");
    if charts || visual {
        out.push_str(r#"
Chart example {"title":"Output","chart":"line","labels":["Mon","Tue"],"unit":" MW","series":[{"name":"Power","values":[12,18]}]}. Use line, bar, scatter (numeric labels), pie or donut. Match every series length to labels. Pie and donut need one nonnegative series and at most six slices."#);
    }
    if flow || visual {
        out.push_str(r#"
Flow example {"title":"Production","flow":["Ore",{"title":"Smelt","detail":"Make ingots","icon":"process","via":"Belt"},["Plates","Rods"],"Assembly"]}. Each step flows down. Nested arrays show parallel branches that rejoin. Optional icons: source, power, storage, build, process, compute, check, branch, time, file."#);
    }
    if overview || flow || visual || charts {
        out.push_str(r#"
Status example {"title":"Station","meters":[["Energy",42]],"rows":[["Beacon","Offline","warn"]],"stats":[["Output","80 MW","good"]],"note":"Estimates"}. These fields also work below other visuals. Meters are 0–100. Optional tones are good, warn and bad."#);
    }
    if pictures || visual {
        out.push_str(r#"
For an actual image saved in this chat, use ![Caption](name.png) exactly where it belongs. For a grid use {"title":"Field guide","gallery":[{"image":"name.png","title":"Name","detail":"Caption"}]}. Use profiles instead of gallery for portraits with adjacent text. Use exact image filenames confirmed in this chat. For pictures attached to the current prompt, use attachment:1 through attachment:4 in order, including in gallery or profiles. No URLs, paths or placeholders. Generate missing artwork through an available image tool if requested. Do not paste image bytes."#);
    }
    if illustration {
        out.push_str(r##"
For a custom drawing use a separate fenced svg block with viewBox, title and optional desc. Supported elements: g, rect, circle, ellipse, line, polyline, convex polygon, text. Use simple numeric coordinates, fill, stroke, stroke-width, font-size, text-anchor and hex colors. Use a background rectangle for contrast. No paths, transforms, styles, scripts, references or external images."##);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inline_visuals_include_relevant_examples_only() {
        let hint = |s| {
            let mut out = String::new();
            guide(&mut out, s);
            out
        };
        assert!(hint("Correct the typo in paragraph.md").is_empty());
        assert!(hint("Make a graph of revenue").contains("series"));
        assert!(!hint("Make a graph of revenue").contains("gallery"));
        assert!(hint("Draw a diagram").contains("viewBox"));
        assert!(hint("show the production chain").contains("parallel"));
        assert!(hint("Illustrated field guide").contains("gallery"));
    }
}
