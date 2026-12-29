//! Authorized Knowledge Base retrieval honoring Org / Department / Employee boundaries.

use zenvio_protocol::{DepartmentId, EmployeeId, KnowledgeDoc, OrgId, PermissionLevel};

#[derive(Debug, Clone)]
pub struct KnowledgeMatch {
    pub doc: KnowledgeDoc,
    pub score: usize,
}

/// Search knowledge documents belonging to `owner_employee_id` (or their department's
/// shared docs in the same org) ranked by keyword & CJK bigram overlap.
pub fn search_recipient_knowledge(
    docs: &[KnowledgeDoc],
    org_id: &OrgId,
    owner_employee_id: &EmployeeId,
    owner_department_id: &DepartmentId,
    query: &str,
) -> Vec<KnowledgeMatch> {
    let query_tokens = tokenize(query);
    if query_tokens.is_empty() {
        return Vec::new();
    }

    let mut matches: Vec<KnowledgeMatch> = docs
        .iter()
        .filter(|doc| {
            &doc.org_id == org_id
                && (&doc.owner_employee_id == owner_employee_id
                    || (&doc.department_id == owner_department_id
                        && matches!(
                            doc.permission_level,
                            PermissionLevel::OrgPublic | PermissionLevel::Department
                        )))
        })
        .filter_map(|doc| {
            let score = score_doc(doc, &query_tokens, query);
            if score > 0 {
                Some(KnowledgeMatch {
                    doc: doc.clone(),
                    score,
                })
            } else {
                None
            }
        })
        .collect();

    // Sort by descending relevance; break ties by preferring less sensitive docs only if equal score,
    // wait: if sensitive keywords match strongly, higher score wins naturally!
    matches.sort_by(|a, b| b.score.cmp(&a.score));
    matches
}

/// Filter docs visible to `viewer` when browsing their own workspace KB panel.
pub fn visible_docs_for_viewer(
    docs: &[KnowledgeDoc],
    viewer_org_id: &str,
    viewer_dept_id: &str,
    viewer_employee_id: &str,
) -> Vec<KnowledgeDoc> {
    docs.iter()
        .filter(|doc| {
            if doc.org_id != viewer_org_id {
                return false;
            }
            match doc.permission_level {
                PermissionLevel::OrgPublic => true,
                PermissionLevel::Department => {
                    doc.department_id == viewer_dept_id || doc.owner_employee_id == viewer_employee_id
                }
                PermissionLevel::Personal | PermissionLevel::Sensitive => {
                    doc.owner_employee_id == viewer_employee_id
                }
            }
        })
        .cloned()
        .collect()
}

fn score_doc(doc: &KnowledgeDoc, query_tokens: &[String], raw_query: &str) -> usize {
    let title_lower = doc.title.to_lowercase();
    let content_lower = doc.content.to_lowercase();
    let tags_lower: Vec<String> = doc.tags.iter().map(|t| t.to_lowercase()).collect();
    let raw_lower = raw_query.to_lowercase();

    let mut score = 0usize;

    // Exact tag matches carry high weight
    for tag in &tags_lower {
        if !tag.is_empty() && raw_lower.contains(tag) {
            score += 12;
        }
    }

    for tok in query_tokens {
        if tok.chars().count() < 2 {
            continue;
        }
        if tags_lower.iter().any(|t| t.contains(tok)) {
            score += 8;
        }
        if title_lower.contains(tok) {
            score += 5;
        }
        if content_lower.contains(tok) {
            score += 2;
        }
    }

    score
}

/// Lightweight bilingual (ASCII word + CJK 2-gram) tokenizer for deterministic local retrieval.
fn tokenize(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let lower = input.to_lowercase();

    // 1. ASCII alphanumeric words
    let mut ascii_buf = String::new();
    let mut cjk_buf: Vec<char> = Vec::new();

    for ch in lower.chars() {
        if ch.is_ascii_alphanumeric() {
            if !cjk_buf.is_empty() {
                push_cjk_ngrams(&cjk_buf, &mut tokens);
                cjk_buf.clear();
            }
            ascii_buf.push(ch);
        } else if is_cjk(ch) {
            if !ascii_buf.is_empty() {
                tokens.push(std::mem::take(&mut ascii_buf));
            }
            cjk_buf.push(ch);
        } else {
            if !ascii_buf.is_empty() {
                tokens.push(std::mem::take(&mut ascii_buf));
            }
            if !cjk_buf.is_empty() {
                push_cjk_ngrams(&cjk_buf, &mut tokens);
                cjk_buf.clear();
            }
        }
    }

    if !ascii_buf.is_empty() {
        tokens.push(ascii_buf);
    }
    if !cjk_buf.is_empty() {
        push_cjk_ngrams(&cjk_buf, &mut tokens);
    }

    tokens.sort();
    tokens.dedup();
    tokens
}

fn push_cjk_ngrams(chars: &[char], out: &mut Vec<String>) {
    if chars.len() < 2 {
        return;
    }
    for win in chars.windows(2) {
        let s: String = win.iter().collect();
        if !is_stop_bigram(&s) {
            out.push(s);
        }
    }
    if chars.len() >= 3 {
        for win in chars.windows(3) {
            let s: String = win.iter().collect();
            out.push(s);
        }
    }
}

fn is_cjk(ch: char) -> bool {
    matches!(ch as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF)
}

fn is_stop_bigram(s: &str) -> bool {
    matches!(
        s,
        "一下" | "帮我" | "请问" | "大家" | "目前" | "情况" | "能否" | "可以" | "需要"
    )
}
