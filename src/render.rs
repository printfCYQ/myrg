//! 结果渲染与输出(v4/v5)。
//!
//! 这里是"数据 → 文本"的唯一出口:
//!   - 普通模式:命中行 `file:line:text`
//!   - 上下文模式:命中行 ':'、上下文行 '-'、不相邻块与文件之间 `--`
//!   - `-o`:每个匹配片段独立成行
//!   - `-l` 只列文件 / `-c` 计数 / `--json` JSON lines
//!
//! stdout 的所有写入都走 emit(错误向上传播,BrokenPipe 由 main 识别),
//! 这正是 broken pipe 不再 panic 的机制:worker 只产数据,打印集中在一处。

use std::collections::HashSet;
use std::io::{self, Write};
use std::path::PathBuf;

use regex::Regex;

use crate::args::{Args, Style};
use crate::search::FileMatches;

/// --json 的单条输出结构:字段固定为 path / line / text。
/// serde 序列化负责转义(引号、反斜杠、中文都安全)。
#[derive(serde::Serialize)]
struct JsonMatch<'a> {
    path: &'a str,
    line: usize,
    text: &'a str,
}

/// 把命中行号转成上下文闭区间(1-based),重叠或相邻的合并。
/// "相邻"的定义:下一个区间起点 <= 上一个终点 + 1
/// (中间没有未显示的行 → rg 也不会打 "--")。
pub fn context_ranges(
    hits: &[usize],
    total: usize,
    before: usize,
    after: usize,
) -> Vec<(usize, usize)> {
    let ranges = hits
        .iter()
        .map(|&l| (l.saturating_sub(before).max(1), (l + after).min(total)))
        .collect::<Vec<_>>();

    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (s, e) in ranges {
        match merged.last_mut() {
            Some(last) if s <= last.1 + 1 => last.1 = last.1.max(e),
            _ => merged.push((s, e)),
        }
    }
    merged
}

/// 统一输出:所有 stdout 写入都走这里,错误向上传播。
/// BrokenPipe 由调用方识别 —— 这就是 broken pipe 不再 panic 的机制。
fn emit<W: Write>(out: &mut W, s: &str) -> io::Result<()> {
    writeln!(out, "{s}")
}

/// 渲染并输出全部结果(输出唯一入口)。
/// 返回 (had_match, had_error);stdout 错误(含 BrokenPipe)向上传播。
pub fn process_results<W: Write>(
    out: &mut W,
    results: Vec<(PathBuf, io::Result<FileMatches>)>,
    re: &Regex,
    args: &Args,
    style: &Style,
) -> io::Result<(bool, bool)> {
    let before = args.before_context.max(args.context);
    let after = args.after_context.max(args.context);
    let mut had_match = false;
    let mut had_error = false;
    // 上下文模式下,文件之间也要 "--" 分隔(rg 同款):
    // 普通模式文件之间没有分隔符,只有上下文模式才有
    let mut seen_any_file = false;

    // v5:三种"非逐行渲染"的输出形态,各自早返回(互不嵌套,逻辑最直白)
    if args.json {
        for (path, result) in results {
            let path_str = path.display().to_string();
            match result {
                Ok(fm) => {
                    if !fm.hit_lines.is_empty() {
                        had_match = true;
                    }
                    for &ln in &fm.hit_lines {
                        let text = fm.lines.get(ln - 1).map(String::as_str).unwrap_or("");
                        let payload = serde_json::to_string(&JsonMatch {
                            path: &path_str,
                            line: ln,
                            text,
                        })
                        .expect("JSON 序列化不会失败");
                        emit(out, &payload)?;
                    }
                }
                Err(e) => {
                    eprintln!("myrg: {}: {}", path.display(), e);
                    had_error = true;
                }
            }
        }
        return Ok((had_match, had_error));
    }

    if args.list_files {
        for (path, result) in results {
            match result {
                Ok(fm) => {
                    if fm.hit_lines.is_empty() {
                        continue;
                    }
                    had_match = true;
                    emit(out, &path.display().to_string())?;
                }
                Err(e) => {
                    eprintln!("myrg: {}: {}", path.display(), e);
                    had_error = true;
                }
            }
        }
        return Ok((had_match, had_error));
    }

    if args.count {
        for (path, result) in results {
            match result {
                Ok(fm) => {
                    if fm.hit_lines.is_empty() {
                        continue; // rg -c 只输出有命中的文件
                    }
                    had_match = true;
                    emit(out, &format!("{}:{}", path.display(), fm.hit_lines.len()))?;
                }
                Err(e) => {
                    eprintln!("myrg: {}: {}", path.display(), e);
                    had_error = true;
                }
            }
        }
        return Ok((had_match, had_error));
    }

    for (path, result) in results {
        let path_str = path.display().to_string();
        match result {
            Ok(fm) => {
                if fm.hit_lines.is_empty() {
                    continue;
                }
                if before > 0 || after > 0 {
                    if seen_any_file {
                        emit(out, "--")?;
                    }
                    seen_any_file = true;
                }
                had_match = true;

                if args.only_matching {
                    // -o:每个匹配片段独立成行(rg 同款)
                    for &ln in &fm.hit_lines {
                        let text = &fm.lines[ln - 1];
                        for m in re.find_iter(text) {
                            let line = style.render(
                                &path_str,
                                Some(ln),
                                &text[m.start()..m.end()],
                                re,
                                ':',
                                true,
                            );
                            emit(out, &line)?;
                        }
                    }
                } else if before > 0 || after > 0 {
                    // 上下文模式:合并后的区间依次输出,区间之间 "--"
                    let ranges = context_ranges(&fm.hit_lines, fm.lines.len(), before, after);
                    let hit_set: HashSet<usize> = fm.hit_lines.iter().copied().collect();
                    for (i, (s, e)) in ranges.iter().enumerate() {
                        if i > 0 {
                            emit(out, "--")?;
                        }
                        for ln in *s..=*e {
                            let text = &fm.lines[ln - 1];
                            let line = if hit_set.contains(&ln) {
                                style.render(&path_str, Some(ln), text, re, ':', true)
                            } else {
                                style.render(&path_str, Some(ln), text, re, '-', false)
                            };
                            emit(out, &line)?;
                        }
                    }
                } else {
                    // 普通模式:命中行逐行输出
                    for &ln in &fm.hit_lines {
                        let text = &fm.lines[ln - 1];
                        let line = style.render(&path_str, Some(ln), text, re, ':', true);
                        emit(out, &line)?;
                    }
                }
            }
            Err(e) => {
                eprintln!("myrg: {}: {}", path.display(), e);
                had_error = true;
            }
        }
    }

    Ok((had_match, had_error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_ranges_basic() {
        // 命中行 5,B=2,A=1 → [3,6]
        assert_eq!(context_ranges(&[5], 10, 2, 1), vec![(3, 6)]);
    }

    #[test]
    fn context_ranges_merge_overlapping() {
        // 命中 5 和 7,-C1:窗口 [4,6] 与 [6,8] 相邻 → 合并为 [4,8]
        assert_eq!(context_ranges(&[5, 7], 10, 1, 1), vec![(4, 8)]);
    }

    #[test]
    fn context_ranges_keep_gap() {
        // 命中 5 和 9,-C1:行 7 未显示 → 保持两个区间("--" 分隔)
        assert_eq!(context_ranges(&[5, 9], 10, 1, 1), vec![(4, 6), (8, 10)]);
    }

    #[test]
    fn context_ranges_clamp_to_file_bounds() {
        // 首行往前越界、末行往后越界,都要 clamp 到 [1, total]
        assert_eq!(context_ranges(&[1], 10, 3, 3), vec![(1, 4)]);
        assert_eq!(context_ranges(&[10], 10, 3, 3), vec![(7, 10)]);
    }
}
