//! Full oversight report assembly and Markdown rendering.

use crate::model::StoredEvent;
use crate::score::{OrgSummary, ReviewerScore, score_reviewers, summarize_org};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

/// The complete, deterministic oversight report shared by the CLI, API, and dashboard.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OversightReport {
    pub org: OrgSummary,
    pub reviewers: Vec<ReviewerScore>,
    /// Names of all flagged reviewers, in the same order as `reviewers`.
    pub flagged: Vec<String>,
}

/// Build the oversight report from the stored events.
pub fn build_report(events: &[StoredEvent]) -> OversightReport {
    let reviewers = score_reviewers(events);
    let org = summarize_org(events, &reviewers);
    let flagged = reviewers
        .iter()
        .filter(|score| score.flagged)
        .map(|score| score.reviewer.clone())
        .collect();
    OversightReport {
        org,
        reviewers,
        flagged,
    }
}

/// Format a 0..1 rate as a one-decimal percentage.
pub fn format_percent(rate: f64) -> String {
    format!("{:.1}%", rate * 100.0)
}

/// Format an optional rate as a percentage, or `n/a`.
pub fn format_optional_percent(rate: Option<f64>) -> String {
    match rate {
        Some(rate) => format_percent(rate),
        None => "n/a".to_string(),
    }
}

/// Format milliseconds as `123 ms` below one second and `1.2 s` otherwise.
pub fn format_duration_ms(ms: f64) -> String {
    if ms.abs() < 1000.0 {
        format!("{ms:.0} ms")
    } else {
        format!("{:.1} s", ms / 1000.0)
    }
}

/// Format optional milliseconds, or `n/a`.
pub fn format_optional_duration_ms(ms: Option<f64>) -> String {
    match ms {
        Some(ms) => format_duration_ms(ms),
        None => "n/a".to_string(),
    }
}

/// Format canary caught/total, adding a percentage when canaries exist.
pub fn format_canary_catch(caught: u64, total: u64) -> String {
    if total == 0 {
        "0/0".to_string()
    } else {
        let rate = caught as f64 / total as f64;
        format!("{caught}/{total} ({})", format_percent(rate))
    }
}

fn md_cell(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace(['\r', '\n'], " ")
}

/// Render the oversight report as Markdown.
pub fn render_markdown(report: &OversightReport) -> String {
    let mut out = String::new();
    let org = &report.org;

    out.push_str("# Canary Gate oversight report\n\n");
    let _ = writeln!(&mut out, "> **{}**\n", md_cell(&org.headline));

    out.push_str("## Organization summary\n\n");
    out.push_str("| Metric | Value |\n| --- | ---: |\n");
    let _ = writeln!(&mut out, "| Events recorded | {} |", org.total_events);
    let _ = writeln!(
        &mut out,
        "| Decisions (non-canary) | {} |",
        org.total_decisions
    );
    let _ = writeln!(&mut out, "| Canaries planted | {} |", org.total_canaries);
    let _ = writeln!(&mut out, "| Canaries caught | {} |", org.total_caught);
    let _ = writeln!(
        &mut out,
        "| Canary catch rate | {} |",
        format_optional_percent(org.org_catch_rate)
    );
    let _ = writeln!(
        &mut out,
        "| Flagged reviewers | {} |\n",
        org.flagged_reviewers
    );

    out.push_str("## Reviewers\n\n");
    if report.reviewers.is_empty() {
        out.push_str("_No events recorded yet._\n\n");
    } else {
        out.push_str(
            "| Reviewer | Status | Decisions | Approve rate | Median time | Fast (< 2 s) | Longest approve streak | Canaries caught |\n",
        );
        out.push_str("| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |\n");
        for reviewer in &report.reviewers {
            let status = if reviewer.flagged {
                "RUBBER STAMP"
            } else {
                "OK"
            };
            let _ = writeln!(
                &mut out,
                "| {} | {} | {} | {} | {} | {} | {} | {} |",
                md_cell(&reviewer.reviewer),
                status,
                reviewer.decisions,
                format_percent(reviewer.approve_rate),
                format_optional_duration_ms(reviewer.median_time_to_decide_ms),
                format_percent(reviewer.fast_rate),
                reviewer.longest_approve_streak,
                format_canary_catch(reviewer.canary_caught, reviewer.canary_total),
            );
        }
        out.push('\n');
    }

    out.push_str("## Flagged reviewers\n\n");
    let flagged: Vec<&ReviewerScore> = report
        .reviewers
        .iter()
        .filter(|reviewer| reviewer.flagged)
        .collect();
    if flagged.is_empty() {
        out.push_str("_No reviewers are flagged._\n");
    } else {
        for reviewer in flagged {
            let _ = writeln!(
                &mut out,
                "### {} (RUBBER STAMP)\n",
                md_cell(&reviewer.reviewer)
            );
            for reason in &reviewer.reasons {
                let _ = writeln!(&mut out, "- {reason}");
            }
            out.push('\n');
        }
    }

    let _ = writeln!(
        &mut out,
        "---\n_Generated locally by Canary Gate v{}._",
        env!("CARGO_PKG_VERSION")
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatting_helpers_are_stable() {
        assert_eq!(format_percent(0.953488), "95.3%");
        assert_eq!(format_optional_percent(None), "n/a");
        assert_eq!(format_duration_ms(999.0), "999 ms");
        assert_eq!(format_duration_ms(1000.0), "1.0 s");
        assert_eq!(format_duration_ms(29_800.0), "29.8 s");
        assert_eq!(format_canary_catch(2, 10), "2/10 (20.0%)");
        assert_eq!(format_canary_catch(0, 0), "0/0");
    }

    #[test]
    fn markdown_escapes_table_breaking_names() {
        assert_eq!(md_cell("a|b\nc"), "a\\|b c");
    }
}
