//! A portable, silent report with no scripts, links or embedded audio.
use super::number;
use rigzen_core::audio::{Comparison, Origin, RATE};
use std::fmt::Write;

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn signed(value: Option<f64>) -> String {
    match value {
        Some(n) if n.abs() < 0.05 => "0.0".into(),
        Some(n) => format!("{n:+.1}"),
        None => "n/a".into(),
    }
}

fn table(page: &mut String, headers: &[&str]) {
    page.push_str("<div class=scroll><table><thead><tr>");
    for h in headers {
        write!(page, "<th scope=col>{h}</th>").unwrap();
    }
    page.push_str("</tr></thead><tbody>");
}
const END: &str = "</tbody></table></div>";

fn meter(value: Option<f64>) -> String {
    let pct = ((value.unwrap_or(-70.) + 70.) / 70. * 100.).clamp(0., 100.);
    format!(
        "<td><div class=meter><div aria-hidden=true class=track><div class=fill style=\"width:{pct:.2}%\"></div></div><span>{}</span></div></td>",
        number(value)
    )
}

fn warning(code: &str) -> &'static str {
    match code {
        "no_usable_return" => {
            "No usable return. Check the grid input, USB output and loop path before changing gain."
        }
        "possible_clipping" => "Possible clipping. Check each stage for overload.",
        "true_peak_over_full_scale" => "An intersample peak reaches full scale.",
        "low_signal_over_background" => "The signal is less than 10 dB above the background.",
        "check_stereo_return" => "One side is missing or more than 12 dB quieter.",
        "check_mono_cancellation" => "The stereo signal largely cancels when summed to mono.",
        "missing_return_section" => {
            "Part of the DI has no measurable return. Check gates and routing."
        }
        _ => "Review the return before matching levels.",
    }
}

pub(super) fn render(report: &Comparison) -> String {
    let signal = &report.signal;
    let origin = match report.origin {
        Origin::Synthetic => "Synthetic demo · No hardware measurements",
        Origin::Imported => "Imported WAVs · Playback unverified",
        Origin::QcUsb if report.sweep.is_some() => "Automated QC sweep · USB 5 → 7/8",
        Origin::QcUsb => "USB reamp · Audio only",
    };
    let mut page = include_str!("report-head.html").to_owned();
    write!(page,"<header><b>Rigzen</b><span>{origin}</span></header>
        <h1>Level comparison</h1><p>{} passes · {:.1} s of input · 48 kHz · {} dB send attenuation · {:.1} dBFS send peak</p>",
        report.passes.len(),signal.source_frames as f64 / RATE as f64, signal.attenuation_db, signal.send_peak_dbfs).unwrap();
    if let Some(target) = report.target_lufs {
        write!(page,"<div class=note>Suggested trims match the passes at <strong>{target:.1} LUFS</strong> with at least {:.1} dB of measured peak headroom. No trims applied.</div>", -report.ceiling_dbtp).unwrap();
    } else {
        page.push_str("<div class=\"note warn\">Trims withheld. Check routing, levels and the loop before matching.");
        if report
            .trim_blockers
            .contains(&"large_difference_check_routing_and_loop_before_matching")
        {
            page.push_str(" The loudness gap exceeds 12 LU.");
        }
        page.push_str("</div>");
    }
    table(
        &mut page,
        &[
            "Pass",
            "Loudness · LUFS",
            "Peak · dBTP",
            "Range · LU",
            "Trim · dB",
        ],
    );
    for p in &report.passes {
        let l = &p.levels;
        write!(
            page,
            "<tr><th scope=row>{}</th>{}<td>{}</td><td>{}</td><td><strong>{}</strong></td></tr>",
            escape(&p.label),
            meter(l.integrated_lufs),
            number(l.true_peak_dbtp),
            number(l.loudness_range_lu),
            signed(p.suggested_trim_db)
        )
        .unwrap();
    }
    page.push_str(END);
    for p in &report.passes {
        for code in &p.levels.warnings {
            write!(
                page,
                "<p class=warn><b>{}</b> · {}</p>",
                escape(&p.label),
                warning(code)
            )
            .unwrap();
        }
    }
    if let Some(check) = &report.sweep {
        write!(page,"<h2>QC routing and restoration</h2><p>The final working grid matches <strong>{}</strong> byte for byte. Linked outputs 3/4 stayed muted at each check. The lane gain, pan, gate and effect settings were preserved during each USB pass.",escape(&check.returned_to)).unwrap();
        if let Some(slot) = check.h90_slot {
            write!(page, " The H90 check used program {slot:02}.").unwrap();
        }
        page.push_str("</p>");
        table(
            &mut page,
            &[
                "Pass",
                "Setlist",
                "Rows",
                "Input gain",
                "Lane volume",
                "Pan",
                "FX loop",
            ],
        );
        for p in &check.passes {
            let rows = if p.input_row == p.output_row {
                format!("{}", p.input_row)
            } else {
                format!("{} → {}", p.input_row, p.output_row)
            };
            let fx = match p.loop_active {
                Some(true) => "Active",
                Some(false) => "Bypassed",
                None => "—",
            };
            let pan = if p.pan == 0.5 {
                "Center".into()
            } else {
                format!("{:.3}", p.pan)
            };
            write!(page,"<tr><th scope=row>{}</th><td>{}</td><td>{rows}</td><td>{:.2} dB</td><td>{:.2} dB</td><td>{pan}</td><td>{fx}</td></tr>",
                escape(&p.label),escape(&p.setlist),p.input_gain_db,p.output_db).unwrap();
        }
        page.push_str(END);
        let refreshed = check
            .passes
            .iter()
            .filter(|p| p.firmware_stamp_refreshed)
            .map(|p| escape(&p.label))
            .collect::<Vec<_>>();
        if !refreshed.is_empty() {
            write!(page,"<p>CorOS refreshed the firmware version fields in the temporary working grids for {}. No presets were saved.</p>",refreshed.join(" and ")).unwrap();
        }
    }
    page.push_str("<h2>What changed</h2><p>Each row compares the second sound with the first. Negative values mean the second is quieter. Section times start when the DI begins.</p>");
    let sections = signal.source_sections_lufs.len();
    let titles = (0..sections)
        .map(|i| {
            let end = ((i + 1) * 10).min(signal.source_frames.div_ceil(RATE));
            format!("{}–{end} s · LU", i * 10)
        })
        .collect::<Vec<_>>();
    let mut headers = vec!["From → To", "Overall · LU", "Peak · dB"];
    headers.extend(titles.iter().map(String::as_str));
    table(&mut page, &headers);
    for d in &report.differences {
        write!(
            page,
            "<tr><th scope=row>{} → {}</th><td><strong>{}</strong></td><td>{}</td>",
            escape(&d.from),
            escape(&d.to),
            signed(d.change_lu),
            signed(d.change_peak_db)
        )
        .unwrap();
        for section in &d.sections_change_lu {
            write!(page, "<td>{}</td>", signed(*section)).unwrap();
        }
        page.push_str("</tr>");
    }
    page.push_str(END);
    page.push_str("<details open><summary>Stereo and decay</summary><p>RMS levels in dBFS. Mono loss shows how much level disappears when the sides are averaged.</p>");
    table(
        &mut page,
        &[
            "Pass",
            "Left",
            "Right",
            "Combined",
            "Mono loss · dB",
            "Before",
            "Tail",
        ],
    );
    for p in &report.passes {
        let l = &p.levels;
        write!(page, "<tr><th scope=row>{}</th>", escape(&p.label)).unwrap();
        for v in [
            l.left_rms_dbfs,
            l.right_rms_dbfs,
            l.rms_dbfs,
            l.mono_loss_db,
            l.before_rms_dbfs,
            l.tail_rms_dbfs,
        ] {
            write!(page, "<td>{}</td>", number(v)).unwrap();
        }
        page.push_str("</tr>");
    }
    page.push_str(END);
    page.push_str("</details><details open><summary>Tonal balance</summary><p>Filtered RMS in dBFS. The bands overlap and describe this performance only.</p>");
    table(
        &mut page,
        &["Pass", "Below 250 Hz", "250 Hz – 2.5 kHz", "Above 2.5 kHz"],
    );
    for p in &report.passes {
        write!(page, "<tr><th scope=row>{}</th>", escape(&p.label)).unwrap();
        for v in p.levels.bands_rms_dbfs {
            page.push_str(&meter(v));
        }
        page.push_str("</tr>");
    }
    page.push_str(END);
    let label_note = if report.sweep.is_some() {
        "Labels match the recorded QC readbacks."
    } else {
        "Labels are unverified."
    };
    write!(page,"</details><footer><span>{label_note} Unavailable readings appear as n/a. Level bars span −70 to 0.</span><span>Send SHA-256 · <code>{}</code></span></footer></body></html>",&signal.send_wav_sha256[..12]).unwrap();
    page
}
