// SPDX-License-Identifier: Apache-2.0
//! Standalone reports. Only static markup is trusted, including when guides are untrusted.
use std::io::{self, Write};

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub fn start(
    out: &mut dyn Write,
    title: &str,
    caption: &str,
    columns: [&str; 4],
) -> io::Result<()> {
    write!(
        out,
        r#"<!doctype html><html lang="en"><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<meta name="viewport" content="width=device-width, initial-scale=1"><title>OctoFHIR · {}</title>
<style>
*{{box-sizing:border-box}}body{{margin:3vw auto;padding:0 3vw;max-width:94rem;color:#172f42;background:#f6f8fa;font:16px/1.5 system-ui}}
header{{color:#006a61;letter-spacing:.12em;font-weight:700}}h1{{margin:.4rem 0}}p{{overflow-wrap:anywhere}}
input,select{{padding:.6rem;border:1px solid #a5b7c4;border-radius:.35rem;background:white;font:inherit;max-width:100%}}
section{{display:flex;flex-wrap:wrap;align-items:center;gap:.8rem;margin:1.5rem 0}}div{{overflow:auto}}
table{{width:100%;border-collapse:collapse;background:white;text-align:left}}td,th{{padding:.85rem;border-bottom:1px solid #d7e1e8;vertical-align:top;overflow-wrap:anywhere;min-width:8rem;white-space:pre-line}}
th{{background:#163449;color:white}}td:first-child{{font-weight:600;color:#006a61}}
[data-kind=breaking] td:first-child,[data-kind=newly_invalid] td:first-child{{color:#ae2130}}
[data-kind=warning] td:first-child,[data-kind=unresolved] td:first-child{{color:#845100}}
</style><header>OCTOFHIR / LOCAL REPORT</header><h1>{}</h1><p>{}</p>
<section><input type="search" id="query" aria-label="Filter rows" placeholder="Search all columns">
<select id="kind" aria-label="Classification"><option value="">All categories</option></select>
<output id="count" aria-live="polite"></output></section><div><table><thead><tr>"#,
        escape(title),
        escape(title),
        escape(caption)
    )?;
    for heading in columns {
        write!(out, "<th>{}</th>", escape(heading))?;
    }
    write!(out, "</tr></thead><tbody>")
}

pub fn row(out: &mut dyn Write, kind: &str, cells: [&str; 3]) -> io::Result<()> {
    write!(
        out,
        "<tr data-kind=\"{}\"><td>{}</td>",
        escape(kind),
        escape(&kind.replace('_', " "))
    )?;
    for cell in cells {
        write!(out, "<td>{}</td>", escape(cell))?;
    }
    writeln!(out, "</tr>")
}

pub fn end(out: &mut dyn Write, summary: &str) -> io::Result<()> {
    write!(out, "</tbody></table></div><p>{}</p>", escape(summary))?;
    out.write_all(br#"<script>
const rows = [...document.querySelectorAll('tbody tr')];
const byId = id => document.getElementById(id);
const query = byId('query'), kind = byId('kind');
const counts = new Map();
for(const {dataset:{kind:k}} of rows) counts.set(k,(counts.get(k)||0)+1);
for(const [k,n] of counts) kind.add(new Option(k.replaceAll('_',' ')+' ('+n+')',k));
function filter(){
  const q=query.value.toLowerCase().trim();
  let n=0;
  for(const r of rows){
    r.hidden = Boolean((kind.value && kind.value!==r.dataset.kind) || (q && !r.textContent.toLowerCase().includes(q)));
    if(!r.hidden) n++;
  }
  byId('count').textContent=n+' of '+rows.length+' rows';
}
query.oninput=kind.onchange=filter; filter();
</script></html>"#)
}

#[cfg(feature = "impact")]
pub fn assessment(out: &mut dyn Write, result: &serde_json::Value) -> io::Result<()> {
    let mut location = format!("#{} · file {}", result["index"], result["file"]);
    for field in ["line", "entry"] {
        if let Some(n) = result[field].as_u64() {
            location.push_str(&format!(" · {field} {n}"));
        }
    }
    let verdict = |side: &str| {
        let mut text = match result[side]["valid"].as_bool() {
            Some(true) => "Valid",
            Some(false) => "Invalid",
            None => "Unresolved",
        }
        .to_owned();
        for issue in result[side]["issues"].as_array().into_iter().flatten() {
            let path = issue["path"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string())
                })
                .collect::<Vec<_>>()
                .join(".")
                .replace(".[", "[");
            text.push_str(&format!(
                "\n{} {} {path}",
                issue["severity"].as_str().unwrap_or_default(),
                issue["code"].as_str().unwrap_or_default()
            ));
            if let Some(key) = issue["constraint"].as_str() {
                text.push_str(&format!(" ({key})"));
            }
        }
        text
    };
    let status = result["status"].as_str().unwrap_or("unresolved");
    let hint = match status {
        "newly_invalid" => "Check the failing paths against the updated profile before migration.",
        "unresolved" => result["error"]
            .as_str()
            .unwrap_or("Check input and profile resolution."),
        "unchanged_invalid" => "Review pre-existing issues separately.",
        _ => "",
    };
    row(
        out,
        status,
        [
            &location,
            &verdict("before"),
            &format!("{}\n{hint}", verdict("after")),
        ],
    )
}

pub fn changes(out: &mut dyn Write, name: &str, changes: &[fhir_diff::Change]) -> io::Result<()> {
    for change in changes {
        let guidance = match change.rule {
            x if x.contains("binding") || x.contains("code") || x.contains("value-set") => {
                "Review stored codes and validate against the target terminology version."
            }
            x if x.contains("slice") || x.contains("extension") => {
                "Check discriminator values, extension URLs and slice cardinalities."
            }
            x if x.contains("invariant") => {
                "Evaluate the updated expression on representative resources."
            }
            x if x.contains("search") || x.contains("interaction") => {
                "Replay affected integration queries against a staging endpoint."
            }
            _ if change.severity == fhir_diff::Severity::Breaking => {
                "Run impact on representative data and inspect newly invalid records."
            }
            _ => "Review the definition before adopting the new package.",
        };
        row(
            out,
            change.severity.as_str(),
            [
                name,
                &format!("{}\n{}", change.path, change.rule),
                &format!("{}\n{}", change.message, guidance),
            ],
        )?;
    }
    Ok(())
}

pub fn comparison(out: &mut dyn Write, old: &str, new: &str) -> io::Result<()> {
    start(
        out,
        "Guide changes",
        &format!(
            "{old} → {new} · Potential changes only. Use impact to measure validation outcomes."
        ),
        [
            "Risk",
            "Definition",
            "Path and rule",
            "Change and next steps",
        ],
    )
}
