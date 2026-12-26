//! myrg —— 练习用的迷你版 ripgrep(v3:多线程并行)
//!
//! 相比 v0 的变化:
//!   1. 默认按【正则】解释模式(引入 regex crate,与 rg 同源的 Rust regex 引擎);
//!      v0 的字面量语义改由 -F 开关保留(与 rg 行为对齐)
//!   2. 新增 -i 忽略大小写(RegexBuilder::case_insensitive)
//!   3. 参数解析交给 clap(derive 宏):手写的 args[0]/args[1] 校验退役。
//!      对比 v0 你会发现:参数类型、--help、错误提示、退出码,全是白送的。
//!
//! v2 新增:目录递归(walkdir)——
//!   传目录自动递归搜索所有普通文件;
//!   跳过隐藏项(.git、.hidden 等以 . 开头的名字);
//!   跳过二进制文件(行中出现 NUL 字节即判定)—— 三者均与 rg 默认行为对齐。
//!
//! v3 新增:多线程并行搜索 ——
//!   文件列表均分成若干块,每块一个线程并行"打开+匹配",
//!   结果按块顺序合并:输出顺序与单线程版完全一致。
//!   并行只改变"找得快不快",绝不改变"找什么、什么顺序"。
//!
//! 用法:
//!     myrg [选项] <pattern> <file>...
//!     myrg qu.ck sample.txt     # 正则:. 匹配任意字符 → 命中 quick
//!     myrg -F qu.ck sample.txt  # 字面量:. 就是点号 → 零匹配(等价 v0)
//!     myrg -i quick sample.txt  # 忽略大小写 → QUICK 也命中
//!
//! 退出码约定不变:0 有匹配 / 1 无匹配 / 2 用法或 IO 错误
//! (clap 缺参数时也以 2 退出,恰好一致 —— 这就是选 clap 的隐性红利之一)

use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;

use clap::Parser;
use regex::{Regex, RegexBuilder};
use walkdir::{DirEntry, WalkDir};

/// v1 核心变化:用 clap 的 derive 宏把参数解析变成【声明】。
///
/// 结构体字段 = 命令行参数:
///   - `pattern` / `files` 是位置参数(按顺序填)
///   - `bool` 字段自动变成开关(存在即 true),短名由 #[arg(short)] 指定
///   - doc 注释自动成为 --help 里的说明文字
/// 对比 v0 手写的 `args.len() < 2` 校验:类型安全 + 帮助文档 + 错误提示,
/// 全部编译期生成,这就是"库替你做了什么"的直观感受。
#[derive(Parser)]
#[command(name = "myrg", version, about = "练习用迷你 ripgrep:正则搜索文件内容(v1)")]
struct Args {
    /// 搜索模式(默认按正则解释;配合 -F 按字面量)
    pattern: String,

    /// 待搜索的文件,可多个(v2 将支持目录递归)
    ///
    /// 注意 required = true:Vec 类型默认【可以为空】,如果不加它,
    /// `myrg quick` 会成为合法调用(0 个文件 → 静默无匹配退出 1),
    /// 而 v0 和 rg 都要求至少一个目标 —— 约束要显式找回来。
    #[arg(required = true, value_name = "FILE")]
    files: Vec<PathBuf>,

    /// 按固定字符串搜索,不解释正则(等价 rg -F)
    #[arg(short = 'F', long = "fixed-strings")]
    fixed_strings: bool,

    /// 忽略大小写(等价 rg -i)
    #[arg(short = 'i', long = "ignore-case")]
    ignore_case: bool,
}

/// 把命令行的 pattern + 两个开关编译成一个 Regex。
///
/// 关键设计:
///   1. -F 时先 regex::escape() 把元字符转义(用户的 "a.c" → 正则里的 "a\.c"),
///      让引擎按字面量匹配 —— 而不是另写一套 contains 分支。
///      一条代码路径、两种语义,分支越少 bug 越少。
///   2. RegexBuilder 允许逐项配置(case_insensitive 等),
///      v4 加 --smart-case 时就在这里扩展。
///
/// 为什么是"编译一次"?正则编译有成本,绝不能放进逐行循环里。
/// main 里编译一次,以 &Regex 引用传给所有文件复用 —— 和 rg 的做法一致。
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

/// 核心搜索函数(v1 版):在 `reader` 逐行提供的文本里查找 `re` 的匹配。
///
/// 与 v0 的唯一差异:匹配判断从 `line.contains(pattern)` 换成 `re.is_match(&line)`。
/// 函数签名从 `pattern: &str` 换成 `re: &Regex` ——
/// 编译好的正则以引用传入,任意多个文件共享同一份编译产物。
///
/// 保留 v0 的设计:泛型 `R: BufRead` 让单元测试直接喂内存字符串,不碰磁盘。
fn find_matches<R: BufRead>(re: &Regex, reader: R) -> io::Result<Vec<(usize, String)>> {
    let mut matches = Vec::new();

    for (idx, line) in reader.lines().enumerate() {
        // 非法 UTF-8 行会在此返回 Err 并向上传播(与 v0 相同,仍是待改进点)
        let line = line?;

        // 二进制检测(rg 的简化版):行中出现 NUL(\0)字节 → 判定为二进制文件,
        // 放弃整个文件。rg 默认也是如此(检测到 NUL 静默跳过,除非 --binary)。
        if line.contains('\0') {
            return Ok(Vec::new());
        }

        // 正则引擎接管匹配:v0 是子串包含,v1 是模式匹配
        if re.is_match(&line) {
            matches.push((idx + 1, line));
        }
    }

    Ok(matches)
}

/// 判断 walkdir 条目是否为隐藏项(名字以 . 开头)。
/// 非 UTF-8 文件名(to_str 为 None)按隐藏处理 —— 从简。
fn is_hidden(entry: &DirEntry) -> bool {
    entry
        .file_name()
        .to_str()
        .map(|s| s.starts_with('.'))
        .unwrap_or(false)
}

/// 收集待搜索的文件列表(v2 核心):
///   - 显式指定的文件 → 直接返回(隐藏文件显式传也搜,与 rg 一致)
///   - 目录 → walkdir 递归收集所有普通文件,跳过隐藏项(.git 等)
///   - sort_by_file_name():让输出顺序确定,便于测试与对照
///   - 遍历错误(权限不足等)静默跳过 —— rg 会报错,记录为待改进
///
/// filter_entry 的 depth == 0 豁免是 v3 的重要修复:
/// walkdir 对根 "." 的 file_name() 会 fallback 成 "." 本身,
/// 若不做豁免,`myrg foo .`(搜当前目录)会把整棵树误判为隐藏而滤空。
/// 根路径是用户显式给的 —— 显式指定就不该被名字猜测拦下(与文件同理)。
fn collect_files(path: &Path) -> Vec<PathBuf> {
    if path.is_file() {
        return vec![path.to_path_buf()];
    }

    WalkDir::new(path)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !is_hidden(e))
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .collect()
}

/// 单文件搜索(v3 抽取):打开文件 → find_matches。
/// 无效 UTF-8(未触发 NUL 检测)按"跳过该文件"处理 —— 返回 Ok(空列表)
/// 而不是 Err。把 v2 的静默哲学收进一个函数,
/// 单文件路径与并行路径共享同一行为,不会再分叉。
fn search_one_file(re: &Regex, path: &Path) -> io::Result<Vec<(usize, String)>> {
    let file = File::open(path)?;
    match find_matches(re, BufReader::new(file)) {
        Ok(hits) => Ok(hits),
        Err(e) if e.kind() == io::ErrorKind::InvalidData => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// v3 核心:并行搜索。
/// 策略 = 切块分发(chunked fan-out):
///   - 把 targets 均分成 n_chunks 块(块数 = min(workers, 文件数)),
///     每块一个线程,线程内逐个文件"打开+匹配",结果存进自己的 Vec
///   - thread::scope 保证:scope 结束时所有线程必然 join —— 不需要
///     'static,线程可以安全借用外部的 &Regex(Regex 实现了 Sync)
///   - 各块结果按块顺序拼接 → 输出顺序 = targets 顺序,与单线程版一致
/// 取舍:不做动态任务队列(如 crossbeam 的 job stealing),切块实现简单、
/// 零额外依赖;块内顺序执行"逐行匹配"这一真正热点,负载均衡已够用。
fn parallel_search(
    targets: &[PathBuf],
    re: &Regex,
    workers: usize,
) -> Vec<(PathBuf, io::Result<Vec<(usize, String)>>)> {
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

fn main() -> ExitCode {
    // clap 接管参数解析。这里用 try_parse() 而不是 parse():
    //   - parse():缺参数时 clap 自己打印错误并以【它的默认退出码 1】结束 ——
    //     但和 grep/rg 的约定冲突(1 = 无匹配,2 = 用法错误)
    //   - try_parse():拿到 Result 自己决定 —— 退出码统一收编为 2,
    //     与 v0 手写版行为完全一致;--help/--version 仍然正常走 0
    let args = match Args::try_parse() {
        Ok(a) => a,
        Err(e) => {
            // e.render() 渲染成完整文本(错误详情 + Usage 提示)
            if e.use_stderr() {
                eprintln!("{}", e.render()); // 用法/参数错误 → stderr,退出码 2
                return ExitCode::from(2);
            }
            println!("{}", e.render()); // --help / --version → stdout,退出码 0
            return ExitCode::SUCCESS;
        }
    };

    // 模式编译一次:非法正则(如 "[")在这里就报错退出,
    // 而不是搜到一半才失败 —— fail fast 原则。
    let re = match build_regex(&args.pattern, args.fixed_strings, args.ignore_case) {
        Ok(re) => re,
        Err(e) => {
            eprintln!("myrg: 非法的正则表达式 '{}': {}", args.pattern, e);
            return ExitCode::from(2);
        }
    };

    let mut had_match = false;
    let mut had_error = false;

    // v3:并行度按 CPU 核心数(上限 12,防止核多的小机器线程膨胀)
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(12);

    for path in &args.files {
        // 不存在的路径:报错并继续(与 v0 相同的批处理语义)
        if !path.exists() {
            eprintln!(
                "myrg: {}: No such file or directory (os error 2)",
                path.display()
            );
            had_error = true;
            continue;
        }

        // v2 核心:目录 → 递归收集全部普通文件;文件 → 单元素列表
        let targets = if path.is_dir() {
            collect_files(path)
        } else {
            vec![path.clone()]
        };

        // v3:并行执行搜索。结果顺序 = targets 顺序(确定性),
        // 无效 UTF-8 的静默跳过已在 search_one_file 里统一处理
        let results = parallel_search(&targets, &re, workers);

        for (target, result) in results {
            match result {
                Ok(hits) => {
                    if !hits.is_empty() {
                        for (lineno, text) in hits {
                            println!("{}:{}:{}", target.display(), lineno, text);
                        }
                        had_match = true;
                    }
                }
                Err(e) => {
                    eprintln!("myrg: {}: {}", target.display(), e);
                    had_error = true;
                }
            }
        }
    }

    if had_error {
        ExitCode::from(2)
    } else if had_match {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

// ============================================================================
// 单元测试(v1 版):find_matches 的签名变成 &Regex,
// 测试 helper 也跟着升级 —— 一个 helper 覆盖 正则/字面量/大小写 三个维度。
// ============================================================================
#[cfg(test)]
mod tests {
    use super::*;

    /// 测试辅助:编译模式后在内存文本上搜索(不碰磁盘)
    fn search(pattern: &str, fixed: bool, ignore_case: bool, text: &str) -> Vec<(usize, String)> {
        let re = build_regex(pattern, fixed, ignore_case).unwrap();
        find_matches(&re, text.as_bytes()).unwrap()
    }

    // ---- 正则语义 ----

    #[test]
    fn regex_meta_works_now() {
        // v1 里程碑:. 是元字符。qu.ck = q,u,任意字符,c,k
        // quack ✓ quick ✓;"qqck" 只有 4 个字符,不匹配
        let hits = search("qu.ck", false, false, "quack\nquick\nqqck\n");
        assert_eq!(
            hits,
            vec![
                (1, "quack".to_string()),
                (2, "quick".to_string()),
            ]
        );
    }

    #[test]
    fn regex_classes_and_quantifiers() {
        // \d{4} 匹配四位数字
        let hits = search(r"\d{4}", false, false, "year 2024\nno digits\nv123\n");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, 1);
    }

    #[test]
    fn regex_anchor_matches_line_start() {
        // ^ 锚定行首:只匹配以 fn 开头的行
        let hits = search(r"^fn ", false, false, "fn main() {}\n  fn indented()\nfnx()\n");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].1, "fn main() {}");
    }

    // ---- -F 字面量语义 ----

    #[test]
    fn fixed_strings_escapes_meta() {
        // -F 时 . 就是字面点号:qu.ck 只匹配真的写了 "qu.ck" 的行
        let hits = search("qu.ck", true, false, "quack\nquick\nqu.ck\n");
        assert_eq!(hits, vec![(3, "qu.ck".to_string())]);
    }

    // ---- -i 大小写 ----

    #[test]
    fn case_insensitive_matches_both() {
        let hits = search("quick", false, true, "QUICK\nquick\nQuick\n");
        assert_eq!(hits.len(), 3);
    }

    #[test]
    fn case_sensitive_by_default() {
        // 不加 -i:QUICK 不命中
        assert!(search("quick", false, false, "QUICK\n").is_empty());
    }

    // ---- 组合与边界 ----

    #[test]
    fn fixed_plus_insensitive() {
        // -F -i:字面量 + 忽略大小写,两条路径可叠加
        let hits = search("qu.ck", true, true, "QU.ck\nqu.ck\nQUICK\n");
        assert_eq!(hits.len(), 2); // 前两行;QUICK 不含字面 "qu.ck"
    }

    #[test]
    fn empty_pattern_matches_every_line() {
        // 空正则匹配一切行(rg "" 的行为也是如此)
        let hits = search("", false, false, "ab\ncd\n");
        assert_eq!(hits.len(), 2);
    }

    #[test]
    fn handles_crlf_line_endings() {
        // 保留 v0 的回归保护:\r\n 剥离
        let hits = search("foo", false, false, "foo\r\nbar\r\n");
        assert_eq!(hits, vec![(1, "foo".to_string())]);
    }

    #[test]
    fn invalid_regex_is_rejected() {
        // 未闭合的字符类是非法正则 —— main 层据此报错退出码 2
        assert!(build_regex("[", false, false).is_err());
    }

    // ---- v2:目录递归与二进制检测 ----

    #[test]
    fn binary_file_is_skipped() {
        // 行中出现 NUL 字节 → 判定为二进制 → 整个文件放弃(rg 同款行为)
        assert!(search("quick", false, false, "quick\0 binary\nplain\n").is_empty());
    }

    #[test]
    fn text_file_with_late_nul_still_skipped() {
        // NUL 出现在后面几行也一样:宁可整文件跳过,不输出乱码
        assert!(search("plain", false, false, "plain\nline with \0 nul\n").is_empty());
    }

    #[test]
    fn collect_files_recurses_and_skips_hidden() {
        // 构造临时目录结构(用纳秒时间戳防并发冲突):
        //   base/visible.txt, base/sub/nested.txt,
        //   base/.hidden/secret.txt, base/.dotfile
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

        assert!(names.contains(&"visible.txt".to_string()), "应包含顶层文件");
        assert!(
            names.contains(&"nested.txt".to_string()),
            "应递归收集 sub/nested.txt"
        );
        assert!(
            !names.contains(&"secret.txt".to_string()),
            "隐藏目录 .hidden 里的文件不应被收集"
        );
        assert!(
            !names.contains(&".dotfile".to_string()),
            "隐藏文件不应被收集"
        );

        std::fs::remove_dir_all(&base).unwrap(); // 清理临时目录
    }

    // ---- v3:并行 ----

    #[test]
    fn parallel_search_order_and_completeness() {
        // 8 个临时文件,偶数编号含命中(4 处),4 线程并行:
        // 结果不漏不重,且顺序 = collect_files 顺序(确定性)
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("myrg_v3_test_{nanos}"));
        std::fs::create_dir_all(&base).unwrap();
        for i in 0..8 {
            let text = if i % 2 == 0 {
                format!("hit{i}\n")
            } else {
                format!("miss{i}\n")
            };
            std::fs::write(base.join(format!("f{i}.txt")), text).unwrap();
        }

        let targets = collect_files(&base);
        let re = build_regex(r"hit\d", false, false).unwrap();
        let results = parallel_search(&targets, &re, 4);

        let hit_files: Vec<String> = results
            .iter()
            .filter(|(_, r)| r.as_ref().map(|h| !h.is_empty()).unwrap_or(false))
            .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();

        assert_eq!(
            hit_files,
            vec!["f0.txt", "f2.txt", "f4.txt", "f6.txt"],
            "4 处命中,顺序确定"
        );
        assert_eq!(results.len(), 8, "每个文件都有结果(空命中也算)");

        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn single_file_search_skips_invalid_utf8() {
        // v3 抽取 search_one_file 后的行为回归:
        // 无效 UTF-8 → Ok(空列表)而不是 Err(静默跳过哲学的统一收口)
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("myrg_v3_utf8_{nanos}"));
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("bad.txt"), [0xFF, 0xFE, b'x']).unwrap();

        let re = build_regex("x", false, false).unwrap();
        let result = search_one_file(&re, &base.join("bad.txt"));
        assert_eq!(result.unwrap(), Vec::<(usize, String)>::new());

        std::fs::remove_dir_all(&base).unwrap();
    }
}
