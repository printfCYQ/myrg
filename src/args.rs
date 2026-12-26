//! 命令行参数(clap derive)与渲染样式。
//!
//! 这一模块回答两个问题:
//!   1. 用户在命令行给了什么?(Args / ColorWhen)
//!   2. 输出应该长什么样?(Style + ANSI 常量)

use std::io::{self, IsTerminal};
use std::path::PathBuf;

use clap::{Parser, ValueEnum};
use regex::Regex;

/// ANSI 转义序列 —— "颜色"的本质就是这些不可见控制码。
/// 终端解析它们来上色;非终端(管道/文件)里它们就是乱码,
/// 所以必须 auto 检测 stdout 是否为终端,这也是 rg 进管道自动无色的原理。
const ANSI_RESET: &str = "\x1b[0m";
const ANSI_PATH: &str = "\x1b[1;35m"; // 粗体洋红:文件路径
const ANSI_LINENO: &str = "\x1b[1;32m"; // 粗体绿:行号
const ANSI_MATCH: &str = "\x1b[1;31m"; // 粗体红:命中片段

/// 颜色模式的三种取值(`--color` 的枚举)。
#[derive(ValueEnum, Clone, Debug)]
pub enum ColorWhen {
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
pub struct Style {
    color: bool,
    line_numbers: bool,
}

impl Style {
    pub fn new(when: &ColorWhen, line_numbers: bool) -> Self {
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
    pub fn highlight(&self, text: &str, re: &Regex) -> String {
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
    pub fn render(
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

/// 用 clap derive 声明的完整参数集。
/// `Vec<PathBuf>` 默认可为空,必须显式 required(v1 踩过的语义漂移坑)。
#[derive(Parser)]
#[command(name = "myrg", version, about = "练习用迷你 ripgrep:并行正则搜索(v5)")]
pub struct Args {
    /// 搜索模式(默认按正则解释;配合 -F 按字面量)
    pub pattern: String,

    /// 待搜索的文件或目录,可多个
    #[arg(required = true, value_name = "FILE")]
    pub files: Vec<PathBuf>,

    /// 按固定字符串搜索,不解释正则(等价 rg -F)
    #[arg(short = 'F', long = "fixed-strings")]
    pub fixed_strings: bool,

    /// 忽略大小写(等价 rg -i)
    #[arg(short = 'i', long = "ignore-case")]
    pub ignore_case: bool,

    /// 命中行之后显示 N 行上下文
    #[arg(short = 'A', long = "after-context", value_name = "N", default_value_t = 0)]
    pub after_context: usize,

    /// 命中行之前显示 N 行上下文
    #[arg(short = 'B', long = "before-context", value_name = "N", default_value_t = 0)]
    pub before_context: usize,

    /// 上下文总开关:等价同时给 -B N -A N(与 -A/-B 叠加取较大者)
    #[arg(short = 'C', long = "context", value_name = "N", default_value_t = 0)]
    pub context: usize,

    /// 只输出匹配片段(每个匹配一行;与上下文选项互斥)
    #[arg(
        short = 'o',
        long = "only-matching",
        conflicts_with_all = ["after_context", "before_context", "context"]
    )]
    pub only_matching: bool,

    /// 不显示行号
    #[arg(short = 'N', long = "no-line-number")]
    pub no_line_number: bool,

    /// 颜色模式:auto=stdout 是终端才上色
    #[arg(long = "color", value_enum, default_value_t = ColorWhen::Auto)]
    pub color: ColorWhen,

    /// 只列出命中的文件名(等价 rg -l;与 -c 同时给时 -l 优先)
    #[arg(short = 'l', long = "files-with-matches")]
    pub list_files: bool,

    /// 每文件命中计数,格式 file:count(等价 rg -c)
    #[arg(short = 'c', long = "count")]
    pub count: bool,

    /// JSON lines 输出:每处命中一行 {"path","line","text"}
    #[arg(long = "json", conflicts_with_all = ["only_matching"])]
    pub json: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn render_plain_match_line() {
        let re = build_re("hello");
        let line = render_with(false, true, "f.txt", Some(3), "hello", &re, ':', true);
        assert_eq!(line, "f.txt:3:hello");
    }

    #[test]
    fn render_no_line_number() {
        let re = build_re("hello");
        let line = render_with(false, false, "f.txt", Some(3), "hello", &re, ':', true);
        assert_eq!(line, "f.txt:hello");
    }

    #[test]
    fn render_context_line_uses_dash_and_no_highlight() {
        let re = build_re("hello");
        let line = render_with(false, true, "f.txt", Some(2), "hello", &re, '-', false);
        assert_eq!(line, "f.txt-2-hello");
    }

    #[test]
    fn render_color_wraps_ansi() {
        let re = build_re("b");
        let line = render_with(true, true, "f.txt", Some(1), "abc", &re, ':', true);
        assert!(line.contains(ANSI_PATH), "路径应有洋红");
        assert!(line.contains(ANSI_LINENO), "行号应有绿色");
        assert!(line.contains(&format!("{ANSI_MATCH}b{ANSI_RESET}")), "匹配片段应为红");
        assert!(!line.contains("f.txt:1:abc"), "有 ANSI 时不应是纯文本格式");
    }

    /// 测试辅助:模块内快速编译正则
    fn build_re(pattern: &str) -> Regex {
        crate::search::build_regex(pattern, false, false).unwrap()
    }
}
