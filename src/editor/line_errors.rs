use crate::lsp::Diagnostic;

pub(super) fn worst(problems: &[Diagnostic], line: usize) -> Option<(u8, String)> {
    let from = problems.partition_point(|d| d.start.0 < line);
    let here = problems[from..].iter().take_while(|d| d.start.0 == line && d.start.0 <= d.end.0);
    let problem = here.filter(|d| d.severity <= 2 && !d.message.trim().is_empty()).min_by_key(|d| d.severity)?;
    let text: String = problem.message.chars().take(400).collect();
    Some((problem.severity, text.split_whitespace().collect::<Vec<_>>().join(" ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_worst_problem_that_starts_on_the_line_is_one_line_of_text() {
        let item = |line, severity, message: &str| Diagnostic { start: (line, 0), end: (line + 1, 0), severity, message: message.into(), source: String::new(), raw: serde_json::Value::Null };
        let list = [item(1, 2, "unused"), item(1, 1, "type\n  mismatch"), item(1, 1, "later"), item(2, 3, "note"), item(4, 2, "x")];
        assert_eq!(worst(&list, 1), Some((1, "type mismatch".into())));
        assert_eq!(worst(&list, 4), Some((2, "x".into())));
        for quiet in [0, 2, 3, 5] {
            assert_eq!(worst(&list, quiet), None);
        }
    }
}
