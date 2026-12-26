//! myrg —— 练习用的迷你版 ripgrep(v5:gitignore 感知 / -l / -c / --json)
//!
//! 相比 v3 的变化:
//!   1. `-A/-B/-C <N>`:上下文行 —— 格式与 rg 对齐:
//!      命中行 `file:line:text`、上下文行 `file-line-text`、
//!      不相邻的块之间用 `--` 分隔,相邻窗口自动合并
//!   2. `-o`:只输出匹配片段(每个匹配一行,rg 同款)
//!   3. `-N`:关闭行号(`file:text`)
//!   4. `--color auto|always|never`:颜色 —— 本质是手写 ANSI 转义序列,
//!      auto 模式用 stdout 是否为终端来决定(这正是"rg 进管道没颜色"的原理)
//!   5. Broken pipe 修复:Rust 默认忽略 SIGPIPE,println! 撞上已关闭的管道
//!      会直接 panic;现在统一走 writeln! 检查错误,检测到 BrokenPipe
//!      安静退出 0 —— `myrg ... | head -1` 不再炸
//!
//! v5 新增:
//!   1. .gitignore 感知(ignore crate,与 rg 同一规则引擎):
//!      默认只在 git 仓库里尊重 .gitignore,隐藏项跳过,父目录规则也生效。
//!      搜 target/ 等构建目录的时代结束了
//!   2. `-l` 只列命中文件名 / `-c` 每文件计数(-l 优先,与 rg 相同)
//!   3. `--json`:JSON lines,每处命中一行 {"path","line","text"}
//!      (简化版:rg 的 --json 是 begin/match/end 事件流,这里只做 match)
//!
//! 架构变化:输出从"边搜边打"改为"搜完全部 → 主线程统一渲染"。
//! 并行 worker 只返回数据,所有打印集中在 process_results:
//!   - stdout 错误(含 BrokenPipe)能被捕获而不是 panic
//!   - 上下文/颜色/-o 的渲染逻辑有单一入口,可测试
//!
//! 退出码约定不变:0 有匹配 / 1 无匹配 / 2 用法或 IO 错误

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, BufRead, BufReader, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;

use ignore::WalkBuilder;
use clap::{Parser, ValueEnum};
use regex::{Regex, RegexBuilder};

/// ANSI 转义序列 —— "颜色"的本质就是这些不可见控制码。
/// 终端解析它们来上色;非终端(管道/文件)里它们就是乱码,
/// 所以必须 auto 检测 stdout 是否为终端,这也是 rg 进管道自动无色的原理。
const ANSI_RESET: &str = "\x1b[0m";
const ANSI_PATH: &str = "\x1b[1;35m"; // 粗体洋红:文件路径
const ANSI_LINENO: &str = "\x1b[1;32m"; // 粗体绿:行号
const ANSI_MATCH: &str = "\x1b[1;31m"; // 粗体红:命中片段

// ============================================================================
// 命令行参数(v4)
// ============================================================================

#[derive(ValueEnum, Clone, Debug)]
enum ColorWhen {
    /// stdout 是终端才上色(默认)
    Auto,
    /// 永远上色(管道里也想看颜色时用)
    Always,
    /// 永远不上色
    Never,
}

/// 渲染样式:是否上色、是否显示行号。
/// 把"格式怎么写"的所有分支收进这一个结构,
/// 渲染函数只看样式,不再到处传布尔参数。
struct Style {
    color: bool,
    line_numbers: bool,
}

impl Style {
    fn new(when: &ColorWhen, line_numbers: bool) -> Self {
        let color = match when {
            ColorWhen::Always => true,
            ColorWhen::Never => false,
            ColorWhen::Auto => io::stdout().is_terminal(),
        };
        Self { color, line_numbers }
    }

    /// 高亮正文里的每个匹配片段(color=false 时原样返回)。
    /// 用 find_iter 把行切成 [普通|匹配|普通|匹配...] 拼接;
    /// regex crate 保证空匹配也不会死循环(每次迭代都会前进)。
    fn highlight(&self, text: &str, re: &Regex) -> String {
        if !self.color {
            return text.to_string();
        }
        let mut out = String::new();
        let mut last = 0;
        for m in re.find_iter(text) {
            out.push_str(&text[last..m.start()]);
            out.push_str(ANSI_MATCH);
            out.push_str(&text[m.start()..m.end()]);
            out.push_str(ANSI_RESET);
            last = m.end();
        }
        out.push_str(&text[last..]);
        out
    }

    /// 渲染一行:`path + sep + [lineno + sep] + body`。
    /// rg 的格式约定:命中行用 ':',上下文行用 '-'。
    /// highlight_match=false 用于上下文行 —— rg 不在上下文行里高亮匹配。
    fn render(
        &self,
        path: &str,
        lineno: Option<usize>,
        text: &str,
        re: &Regex,
        sep: char,
        highlight_match: bool,
    ) -> String {
        let body = if highlight_match {
            self.highlight(text, re)
        } else {
            text.to_string()
        };

        let mut s = if self.color {
            format!("{ANSI_PATH}{path}{ANSI_RESET}")
        } else {
            path.to_string()
        };
        s.push(sep);

        if self.line_numbers {
            if let Some(ln) = lineno {
                if self.color {
                    s.push_str(&format!("{ANSI_LINENO}{ln}{ANSI_RESET}"));
                } else {
                    s.push_str(&ln.to_string());
                }
                s.push(sep);
            }
        }
        s.push_str(&body);
        s
    }
}

/// v4:用 clap derive 声明的完整参数集。
/// `Vec<PathBuf>` 默认可为空,必须显式 required(v1 踩过的语义漂移坑)。
#[derive(Parser)]
#[command(name = "myrg", version, about = "练习用迷你 ripgrep:并行正则搜索(v4)")]
struct Args {
    /// 搜索模式(默认按正则解释;配合 -F 按字面量)
    pattern: String,

    /// 待搜索的文件或目录,可多个
    #[arg(required = true, value_name = "FILE")]
    files: Vec<PathBuf>,

    /// 按固定字符串搜索,不解释正则(等价 rg -F)
    #[arg(short = 'F', long = "fixed-strings")]
    fixed_strings: bool,

    /// 忽略大小写(等价 rg -i)
    #[arg(short = 'i', long = "ignore-case")]
    ignore_case: bool,

    /// 命中行之后显示 N 行上下文
    #[arg(short = 'A', long = "after-context", value_name = "N", default_value_t = 0)]
    after_context: usize,

    /// 命中行之前显示 N 行上下文
    #[arg(short = 'B', long = "before-context", value_name = "N", default_value_t = 0)]
    before_context: usize,

    /// 上下文总开关:等价同时给 -B N -A N(与 -A/-B 叠加取较大者)
    #[arg(short = 'C', long = "context", value_name = "N", default_value_t = 0)]
    context: usize,

    /// 只输出匹配片段(每个匹配一行;与上下文选项互斥)
    #[arg(
        short = 'o',
        long = "only-matching",
        conflicts_with_all = ["after_context", "before_context", "context"]
    )]
    only_matching: bool,

    /// 不显示行号
    #[arg(short = 'N', long = "no-line-number")]
    no_line_number: bool,

    /// 颜色模式:auto=stdout 是终端才上色
    #[arg(long = "color", value_enum, default_value_t = ColorWhen::Auto)]
    color: ColorWhen,

    /// 只列出命中的文件名(等价 rg -l;与 -c 同时给时 -l 优先)
    #[arg(short = 'l', long = "files-with-matches")]
    list_files: bool,

    /// 每文件命中计数,格式 file:count(等价 rg -c)
    #[arg(short = 'c', long = "count")]
    count: bool,

    /// JSON lines 输出:每处命中一行 {"path","line","text"}
    #[arg(long = "json", conflicts_with_all = ["only_matching"])]
    json: bool,
}

// ============================================================================
// 模式编译(v1)
// ============================================================================

fn build_regex(pattern: &str, fixed: bool, ignore_case: bool) -> Result<Regex, regex::Error> {
    let source = if fixed {
        regex::escape(pattern)
    } else {
        pattern.to_string()
    };

    let mut builder = RegexBuilder::new(&source);
    builder.case_insensitive(ignore_case);
    builder.build()
}

// ============================================================================
// 搜索核心
// ============================================================================

/// 把文件读成行向量(v4 重构:上下文渲染需要全文件行,不再只返回命中行)。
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
fn search_lines(re: &Regex, lines: &[String]) -> Vec<usize> {
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| re.is_match(line))
        .map(|(idx, _)| idx + 1)
        .collect()
}

/// 单个文件的搜索结果(v4):命中行号 + 全部行内容(渲染上下文用)。
struct FileMatches {
    hit_lines: Vec<usize>,
    lines: Vec<String>,
}

/// 单文件搜索(v3 抽取,v4 升级返回值):
/// 无效 UTF-8(未触发 NUL 检测)按"跳过该文件"处理 —— 返回空结果。
fn search_one_file(re: &Regex, path: &Path) -> io::Result<FileMatches> {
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

/// 判断文件名是否为隐藏项(以 . 开头)。
/// 非 UTF-8 名字(to_str 为 None)按隐藏处理 —— 从简。
fn is_hidden_name(name: &OsStr) -> bool {
    name.to_str().map(|s| s.starts_with('.')).unwrap_or(false)
}

/// 收集待搜索的文件列表(v5:walkdir → ignore crate)。
/// ignore crate 与 rg 使用同一套规则引擎:
///   - .gitignore / .ignore / 全局 gitignore / .git/info/exclude
///   - 默认只在 git 仓库里生效(与 rg 默认一致)
///   - 隐藏项跳过(crate 默认,与我们的 filter_entry 双保险)
/// 根条目 depth == 0 豁免保留:v3 的教训,根 "." 的名字不能拿去猜隐藏。
fn collect_files(path: &Path) -> Vec<PathBuf> {
    if path.is_file() {
        return vec![path.to_path_buf()];
    }

    WalkBuilder::new(path)
        .sort_by_file_name(|a, b| a.cmp(b))
        .filter_entry(|d| d.depth() == 0 || !is_hidden_name(d.file_name()))
        .build()
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .map(|e| e.into_path())
        .collect()
}

/// --json 的单条输出结构:字段固定为 path / line / text。
/// serde 序列化负责转义(引号、反斜杠、中文都安全)。
#[derive(serde::Serialize)]
struct JsonMatch<'a> {
    path: &'a str,
    line: usize,
    text: &'a str,
}

/// v3 并行:切块分发,每块一个 thread::scope 线程,
/// 结果按块顺序合并(输出顺序 = targets 顺序,确定性)。
fn parallel_search(
    targets: &[PathBuf],
    re: &Regex,
    workers: usize,
) -> Vec<(PathBuf, io::Result<FileMatches>)> {
    if targets.is_empty() {
        return Vec::new();
    }

    let n_chunks = workers.min(targets.len());
    let chunk_size = targets.len().div_ceil(n_chunks);

    thread::scope(|s| {
        let handles: Vec<_> = targets
            .chunks(chunk_size)
            .map(|chunk| {
                s.spawn(move || {
                    chunk
                        .iter()
                        .map(|p| {
                            let result = search_one_file(re, p);
                            (p.clone(), result)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();

        handles
            .into_iter()
            .flat_map(|h| h.join().expect("搜索线程 panic:程序有 bug,直接终止"))
            .collect()
    })
}

// ============================================================================
// 上下文与渲染(v4)
// ============================================================================

/// 把命中行号转成上下文闭区间(1-based),重叠或相邻的合并。
/// "相邻"的定义:下一个区间起点 <= 上一个终点 + 1
/// (中间没有未显示的行 → rg 也不会打 "--")。
fn context_ranges(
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

/// 渲染并输出全部结果(v4 的输出唯一入口)。
/// 返回 (had_match, had_error);stdout 错误(含 BrokenPipe)向上传播。
#[allow(clippy::too_many_arguments)]
fn process_results<W: Write>(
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

fn main() -> ExitCode {
    // clap 接管参数解析;try_parse 让我们保持退出码约定(错误 = 2,help = 0)
    let args = match Args::try_parse() {
        Ok(a) => a,
        Err(e) => {
            if e.use_stderr() {
                eprintln!("{}", e.render());
                return ExitCode::from(2);
            }
            println!("{}", e.render());
            return ExitCode::SUCCESS;
        }
    };

    // 模式编译一次,处处复用(fail fast:非法正则在这里就报错)
    let re = match build_regex(&args.pattern, args.fixed_strings, args.ignore_case) {
        Ok(re) => re,
        Err(e) => {
            eprintln!("myrg: 非法的正则表达式 '{}': {}", args.pattern, e);
            return ExitCode::from(2);
        }
    };

    // 样式在输出前确定:auto 模式此刻检查 stdout 是否终端
    let style = Style::new(&args.color, !args.no_line_number);

    let mut had_error = false;
    let mut all_results: Vec<(PathBuf, io::Result<FileMatches>)> = Vec::new();

    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(12);

    for path in &args.files {
        if !path.exists() {
            eprintln!(
                "myrg: {}: No such file or directory (os error 2)",
                path.display()
            );
            had_error = true;
            continue;
        }

        let targets = if path.is_dir() {
            collect_files(path)
        } else {
            vec![path.clone()]
        };

        all_results.extend(parallel_search(&targets, &re, workers));
    }

    // 输出全部在主线程:stdout 错误可捕获,BrokenPipe 安静退出
    let mut stdout = io::stdout().lock();
    let (had_match, search_err) = match process_results(&mut stdout, all_results, &re, &args, &style)
    {
        Ok(v) => v,
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => return ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("myrg: 输出失败: {e}");
            (false, true)
        }
    };
    drop(stdout);
    let had_error = had_error || search_err;

    if had_error {
        ExitCode::from(2)
    } else if had_match {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

// ============================================================================
// 单元测试(v4)
// ============================================================================
#[cfg(test)]
mod tests {
    use super::*;

    /// helper:编译模式后在内存行向量上搜索,返回命中行号
    fn search(pattern: &str, fixed: bool, ic: bool, text: &str) -> Vec<usize> {
        let re = build_regex(pattern, fixed, ic).unwrap();
        let lines: Vec<String> = text.lines().map(String::from).collect();
        search_lines(&re, &lines)
    }

    /// helper:构造内存文本的 Style 渲染
    fn render_with(
        color: bool,
        line_numbers: bool,
        path: &str,
        lineno: Option<usize>,
        text: &str,
        re: &Regex,
        sep: char,
        hm: bool,
    ) -> String {
        Style { color, line_numbers }.render(path, lineno, text, re, sep, hm)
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

    // ---- v2/v3:目录与二进制 ----

    #[test]
    fn collect_files_recurses_and_skips_hidden() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("myrg_v2_test_{nanos}"));
        std::fs::create_dir_all(base.join("sub")).unwrap();
        std::fs::create_dir_all(base.join(".hidden")).unwrap();
        std::fs::write(base.join("visible.txt"), "x").unwrap();
        std::fs::write(base.join("sub/nested.txt"), "x").unwrap();
        std::fs::write(base.join(".hidden/secret.txt"), "x").unwrap();
        std::fs::write(base.join(".dotfile"), "x").unwrap();

        let files = collect_files(&base);
        let names: Vec<String> = files
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();

        assert!(names.contains(&"visible.txt".to_string()));
        assert!(names.contains(&"nested.txt".to_string()));
        assert!(!names.contains(&"secret.txt".to_string()));
        assert!(!names.contains(&".dotfile".to_string()));

        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn binary_file_is_skipped() {
        // NUL 字节 → 二进制判定 → 整个文件放弃(read_lines 层)
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("myrg_v4_bin_{nanos}"));
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("bin.txt"), "quick\0 binary\nplain\n").unwrap();

        let re = build_regex("quick", false, false).unwrap();
        let fm = search_one_file(&re, &base.join("bin.txt")).unwrap();
        assert!(fm.hit_lines.is_empty());

        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn single_file_search_skips_invalid_utf8() {
        // 无效 UTF-8(无 NUL)→ Ok(空结果),静默跳过
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("myrg_v3_utf8_{nanos}"));
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("bad.txt"), [0xFF, 0xFE, b'x']).unwrap();

        let re = build_regex("x", false, false).unwrap();
        let fm = search_one_file(&re, &base.join("bad.txt")).unwrap();
        assert!(fm.hit_lines.is_empty());

        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn parallel_search_order_and_completeness() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("myrg_v3_test_{nanos}"));
        std::fs::create_dir_all(&base).unwrap();
        for i in 0..8 {
            let text = if i % 2 == 0 { format!("hit{i}\n") } else { format!("miss{i}\n") };
            std::fs::write(base.join(format!("f{i}.txt")), text).unwrap();
        }

        let targets = collect_files(&base);
        let re = build_regex(r"hit\d", false, false).unwrap();
        let results = parallel_search(&targets, &re, 4);

        let hit_files: Vec<String> = results
            .iter()
            .filter(|(_, r)| r.as_ref().map(|fm| !fm.hit_lines.is_empty()).unwrap_or(false))
            .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();

        assert_eq!(hit_files, vec!["f0.txt", "f2.txt", "f4.txt", "f6.txt"]);
        assert_eq!(results.len(), 8);

        std::fs::remove_dir_all(&base).unwrap();
    }

    // ---- v4:上下文区间 ----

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

    // ---- v4:渲染 ----

    #[test]
    fn render_plain_match_line() {
        let re = build_regex("hello", false, false).unwrap();
        let line = render_with(false, true, "f.txt", Some(3), "hello", &re, ':', true);
        assert_eq!(line, "f.txt:3:hello");
    }

    #[test]
    fn render_no_line_number() {
        let re = build_regex("hello", false, false).unwrap();
        let line = render_with(false, false, "f.txt", Some(3), "hello", &re, ':', true);
        assert_eq!(line, "f.txt:hello");
    }

    #[test]
    fn render_context_line_uses_dash_and_no_highlight() {
        let re = build_regex("hello", false, false).unwrap();
        let line = render_with(false, true, "f.txt", Some(2), "hello", &re, '-', false);
        assert_eq!(line, "f.txt-2-hello");
    }

    #[test]
    fn render_color_wraps_ansi() {
        let re = build_regex("b", false, false).unwrap();
        let line = render_with(true, true, "f.txt", Some(1), "abc", &re, ':', true);
        assert!(line.contains(ANSI_PATH), "路径应有洋红");
        assert!(line.contains(ANSI_LINENO), "行号应有绿色");
        assert!(line.contains(&format!("{ANSI_MATCH}b{ANSI_RESET}")), "匹配片段应为红");
        assert!(!line.contains("f.txt:1:abc"), "有 ANSI 时不应是纯文本格式");
    }
}
