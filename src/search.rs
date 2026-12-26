//! 单文件搜索核心:读文件、逐行匹配、模式编译。
//!
//! 设计原则(拆分后依然成立):
//!   - `search_lines` 是纯函数(行向量进、行号出),与 IO 完全解耦,
//!     单元测试毫秒级,不碰磁盘;
//!   - 文件层的"异常语义"集中在这三个决定里:
//!       1. 行内出现 NUL → 二进制文件 → 返回空(整个文件放弃)
//!       2. 无效 UTF-8(InvalidData)→ 静默跳过(v2 实战的报错洪水教训)
//!       3. 其他 IO 错误 → 向上传播,由调用方报告

use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::Path;

use regex::{Regex, RegexBuilder};

/// 模式编译:v1 的第一个函数。
/// `-F` 时先 regex::escape 把元字符转义(用户的 "a.c" → 正则里的 "a\.c"),
/// 让引擎按字面量匹配 —— 一条代码路径、两种语义。
/// 正则编译有成本,编译一次、以引用处处复用(绝不放进逐行循环)。
pub fn build_regex(pattern: &str, fixed: bool, ignore_case: bool) -> Result<Regex, regex::Error> {
    let source = if fixed {
        regex::escape(pattern)
    } else {
        pattern.to_string()
    };

    let mut builder = RegexBuilder::new(&source);
    builder.case_insensitive(ignore_case);
    builder.build()
}

/// 把文件读成行向量(v4:上下文渲染需要全文件行,不再只返回命中行)。
/// NUL 检测在此层:任一行含 NUL → 视为二进制 → 返回空(无命中即无输出)。
fn read_lines(path: &Path) -> io::Result<Vec<String>> {
    let file = File::open(path)?;
    let mut lines = Vec::new();
    for line in BufReader::new(file).lines() {
        let line = line?;
        if line.contains('\0') {
            return Ok(Vec::new());
        }
        lines.push(line);
    }
    Ok(lines)
}

/// 纯函数:在行向量里找出所有命中行号(1-based,升序)。
/// 与 IO 完全解耦 —— 单元测试直接喂字符串向量,毫秒级。
pub fn search_lines(re: &Regex, lines: &[String]) -> Vec<usize> {
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| re.is_match(line))
        .map(|(idx, _)| idx + 1)
        .collect()
}

/// 单个文件的搜索结果(v4):命中行号 + 全部行内容(渲染上下文用)。
pub struct FileMatches {
    pub hit_lines: Vec<usize>,
    pub lines: Vec<String>,
}

/// 单文件搜索(v3 抽取,v4 升级返回值):
/// 无效 UTF-8(未触发 NUL 检测)按"跳过该文件"处理 —— 返回空结果。
/// 这是单线程与并行两条路径共享的唯一入口(行为不再分叉)。
pub fn search_one_file(re: &Regex, path: &Path) -> io::Result<FileMatches> {
    let lines = match read_lines(path) {
        Ok(lines) => lines,
        Err(e) if e.kind() == io::ErrorKind::InvalidData => {
            return Ok(FileMatches {
                hit_lines: Vec::new(),
                lines: Vec::new(),
            })
        }
        Err(e) => return Err(e),
    };
    let hit_lines = search_lines(re, &lines);
    Ok(FileMatches { hit_lines, lines })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// helper:编译模式后在内存行向量上搜索,返回命中行号
    fn search(pattern: &str, fixed: bool, ic: bool, text: &str) -> Vec<usize> {
        let re = build_regex(pattern, fixed, ic).unwrap();
        let lines: Vec<String> = text.lines().map(String::from).collect();
        search_lines(&re, &lines)
    }

    /// helper:创建带纳秒时间戳的临时目录(防并发冲突)
    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("myrg_{tag}_{nanos}"));
        std::fs::create_dir_all(&base).unwrap();
        base
    }

    // ---- 正则语义 ----

    #[test]
    fn regex_meta_works_now() {
        // . 是元字符:qu.ck = q,u,任意字符,c,k
        assert_eq!(search("qu.ck", false, false, "quack\nquick\nqqck\n"), vec![1, 2]);
    }

    #[test]
    fn regex_classes_and_quantifiers() {
        assert_eq!(search(r"\d{4}", false, false, "year 2024\nno digits\nv123\n"), vec![1]);
    }

    #[test]
    fn regex_anchor_matches_line_start() {
        assert_eq!(search(r"^fn ", false, false, "fn main() {}\n  fn indented()\nfnx()\n"), vec![1]);
    }

    #[test]
    fn fixed_strings_escapes_meta() {
        assert_eq!(search("qu.ck", true, false, "quack\nquick\nqu.ck\n"), vec![3]);
    }

    #[test]
    fn case_insensitive_matches_both() {
        assert_eq!(search("quick", false, true, "QUICK\nquick\nQuick\n"), vec![1, 2, 3]);
    }

    #[test]
    fn case_sensitive_by_default() {
        assert!(search("quick", false, false, "QUICK\n").is_empty());
    }

    #[test]
    fn fixed_plus_insensitive() {
        assert_eq!(search("qu.ck", true, true, "QU.ck\nqu.ck\nQUICK\n"), vec![1, 2]);
    }

    #[test]
    fn empty_pattern_matches_every_line() {
        assert_eq!(search("", false, false, "ab\ncd\n"), vec![1, 2]);
    }

    #[test]
    fn handles_crlf_line_endings() {
        assert_eq!(search("foo", false, false, "foo\r\nbar\r\n"), vec![1]);
    }

    #[test]
    fn invalid_regex_is_rejected() {
        assert!(build_regex("[", false, false).is_err());
    }

    // ---- 文件层的异常语义 ----

    #[test]
    fn binary_file_is_skipped() {
        // NUL 字节 → 二进制判定 → 整个文件放弃(read_lines 层)
        let base = temp_dir("v4_bin");
        std::fs::write(base.join("bin.txt"), "quick\0 binary\nplain\n").unwrap();

        let re = build_regex("quick", false, false).unwrap();
        let fm = search_one_file(&re, &base.join("bin.txt")).unwrap();
        assert!(fm.hit_lines.is_empty());

        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn single_file_search_skips_invalid_utf8() {
        // 无效 UTF-8(无 NUL)→ Ok(空结果),静默跳过
        let base = temp_dir("v3_utf8");
        std::fs::write(base.join("bad.txt"), [0xFF, 0xFE, b'x']).unwrap();

        let re = build_regex("x", false, false).unwrap();
        let fm = search_one_file(&re, &base.join("bad.txt")).unwrap();
        assert!(fm.hit_lines.is_empty());

        std::fs::remove_dir_all(&base).unwrap();
    }
}
