//! myrg —— 练习用的迷你版 ripgrep(v0)
//!
//! v0 目标:在给定文件中搜索【字面量子字符串】(不解释正则),
//! 按 `文件:行号:内容` 的格式打印结果 —— 和 grep / rg 的输出格式一致。
//!
//! 用法:
//!     myrg <pattern> <file> [file...]
//!
//! 退出码(遵循 grep / rg 的行业惯例,脚本可以用它做判断):
//!     0 = 至少有一个匹配
//!     1 = 没有任何匹配(注意:这不算错误!)
//!     2 = 用法错误,或读文件失败
//!
//! 为什么 v0 不用 clap / regex / walkdir?
//!   先手搓最原始的版本,亲身体会参数解析的繁琐和单线程的局限,
//!   之后每一版引入一个 crate,你才能真正理解"这个库替我做了什么"。

use std::env;
use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::process::ExitCode;

/// 核心搜索函数:在 `reader` 逐行提供的文本里查找 `pattern`。
///
/// 返回所有匹配的 (行号, 行内容) 列表,行号从 1 开始(人类习惯)。
///
/// 设计点:参数用泛型 `R: BufRead` 而不是直接用 `File`。
///   - `BufRead` 是"带缓冲的逐行读取"能力 trait;
///   - `File` 经 `BufReader` 包装后实现它;
///   - 内存中的 `&[u8]` 也实现它。
/// 好处:下面的单元测试可以直接 `text.as_bytes()` 喂字符串,
/// 完全不碰磁盘 —— 这就是"面向 trait 编程"的红利。
fn find_matches<R: BufRead>(pattern: &str, reader: R) -> io::Result<Vec<(usize, String)>> {
    let mut matches = Vec::new();

    // `BufReader::lines()` 返回一个惰性迭代器,每项是 io::Result<String>:
    //   1. 内部有缓冲区(默认 8KB),不是每行都触发一次系统调用,这是性能关键;
    //   2. 自动剥掉行尾的 \n 和 \r\n,拿到的就是"干净"的一行;
    //   3. `enumerate()` 顺带产出从 0 开始的下标,+1 转成行号。
    for (idx, line) in reader.lines().enumerate() {
        // `line?`:遇到 IO 错误(最常见的是文件里混入了非法 UTF-8 字节)
        // 立刻把错误向上传播。rg 对这种情况做"有损替换"继续搜,
        // v0 从简:直接报错。这是留给 v1+ 的改进点之一。
        let line = line?;

        // v0 是【字面量】匹配:只做子串包含。
        // 这恰好对应 rg 的 `-F`(fixed strings)行为 ——
        // 搜 "a.c" 时,"a.c" 和 "axc" 是两回事,点号就是字面的点号。
        if line.contains(pattern) {
            matches.push((idx + 1, line));
        }
    }

    Ok(matches)
}

fn main() -> ExitCode {
    // 收集命令行参数。
    // `env::args()` 的第 0 项是程序自身路径,`skip(1)` 跳过它。
    // collect 成 Vec 是因为后面要按下标取值;真实工程里 v1 会换成 clap。
    let args: Vec<String> = env::args().skip(1).collect();

    // ---- 手写参数校验 ----
    if args.len() < 2 {
        // 用法提示打到 stderr(不算搜索结果,方便管道重定向)
        eprintln!("用法: myrg <pattern> <file> [file...]");
        return ExitCode::from(2);
    }

    let pattern = &args[0]; // 第一个参数:搜索模式
    let files = &args[1..]; // 剩下的全部:待搜索文件列表

    // 两个状态标志,最终决定退出码
    let mut had_match = false; // 本次运行是否出现过匹配
    let mut had_error = false; // 本次运行是否有文件读取出错

    for path in files {
        // `File::open` 拿到的是不带缓冲的文件句柄。
        // 直接在裸 File 上逐行读 = 每行一次系统调用,慢。
        // 所以永远包一层 BufReader 再 lines() —— 这是 Rust 文件 IO 的标准姿势。
        let file = match File::open(path) {
            Ok(f) => BufReader::new(f),
            // 文件打不开(不存在/无权限):打印错误到 stderr,
            // 但【继续】搜剩下的文件 —— 这就是 rg 的行为,批处理友好。
            Err(e) => {
                eprintln!("myrg: {path}: {e}");
                had_error = true;
                continue;
            }
        };

        // 搜索单个文件。"无匹配"是正常情况,不算错误,静默跳过即可。
        match find_matches(pattern, file) {
            Ok(hits) => {
                // 注意顺序:先 is_empty()(借用),再 for(把 hits move 走消费掉)。
                // 反过来写编译器会报 E0382 —— value borrowed here after move。
                if !hits.is_empty() {
                    for (lineno, text) in hits {
                        println!("{path}:{lineno}:{text}");
                    }
                    had_match = true;
                }
            }
            // 读取中途出错(如非法 UTF-8):报错、标记、继续下一个文件
            Err(e) => {
                eprintln!("myrg: {path}: {e}");
                had_error = true;
            }
        }
    }

    // ---- 综合退出码 ----
    // 优先级:出错 > 无匹配 > 成功。
    // `ExitCode` 让 main 直接返回状态码,脚本里 `myrg foo x.txt || echo 没找到` 可用。
    if had_error {
        ExitCode::from(2)
    } else if had_match {
        ExitCode::SUCCESS // = 0
    } else {
        ExitCode::FAILURE // = 1
    }
}

// ============================================================================
// 单元测试:`cargo test` 运行
// 核心逻辑 find_matches 是纯函数(输入 reader、输出结果),
// 所以全部测试都在内存里完成,毫秒级,不碰真实文件。
// ============================================================================
#[cfg(test)]
mod tests {
    use super::*;

    /// 测试辅助:把字符串直接转成 reader 跑搜索,免去写临时文件
    fn search(pattern: &str, text: &str) -> Vec<(usize, String)> {
        find_matches(pattern, text.as_bytes()).unwrap()
    }

    #[test]
    fn finds_basic_match() {
        // 三行文本,只有第 2 行含 "unwrap"
        let hits = search("unwrap", "fn main() {}\nlet x = v.unwrap();\nprintln!(\"ok\");\n");
        assert_eq!(hits, vec![(2, "let x = v.unwrap();".to_string())]);
    }

    #[test]
    fn finds_multiple_matches_in_one_file() {
        // 'o' 出现在第 1、3 行(第 2 行 bar 没有)
        let hits = search("o", "foo\nbar\nboo\n");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].0, 1); // 行号正确
        assert_eq!(hits[1].0, 3);
        assert_eq!(hits[1].1, "boo"); // 行内容正确
    }

    #[test]
    fn no_match_returns_empty() {
        assert!(search("zzz", "hello\nworld\n").is_empty());
    }

    #[test]
    fn literal_search_does_not_interpret_regex() {
        // 关键测试:"." 必须当字面量点号。
        // "abc"/"axc" 都【不】包含子串 "a.c",只有第 2 行真的写了 "a.c"。
        // 如果哪天 v1 引入正则,这个测试就该换语义了 —— 先把它钉死在这。
        let hits = search("a.c", "abc\na.c\naxc\n");
        assert_eq!(hits, vec![(2, "a.c".to_string())]);
    }

    #[test]
    fn handles_crlf_line_endings() {
        // Windows 换行 \r\n:lines() 应把 \r 剥掉,
        // 否则匹配到的行内容末尾会带看不见的 \r,输出格式就脏了
        let hits = search("foo", "foo\r\nbar\r\n");
        assert_eq!(hits, vec![(1, "foo".to_string())]);
    }

    #[test]
    fn empty_input_has_no_matches() {
        assert!(search("x", "").is_empty());
    }

    #[test]
    fn match_at_first_and_last_line() {
        // 边界:首行和末行都要能匹配到
        let hits = search("e", "edge\ncorn\nlife");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].0, 1);
        assert_eq!(hits[1].0, 3);
    }
}
