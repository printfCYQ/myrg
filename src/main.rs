//! myrg —— 练习用的迷你版 ripgrep(bin 入口)。
//!
//! 拆分后这个文件只做"编排":解析参数 → 编译正则 → 收集文件 →
//! 并行搜索 → 渲染输出 → 决定退出码。所有具体逻辑都在 lib 的模块里,
//! 见 lib.rs 的模块说明。
//!
//! main 里保留的两个"全局决策":
//!   1. 退出码约定:0 有匹配 / 1 无匹配 / 2 用法或 IO 错误(与 rg 一致)
//!   2. BrokenPipe 特赦:输出撞上已关闭的管道时安静退出 0
//!      (Rust 默认忽略 SIGPIPE,println! 会 panic;现在错误被 emit 捕获)

use std::io;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser as _; // trait 在作用域内才能调 Args::try_parse
use myrg::args::Args;
use myrg::search::{build_regex, FileMatches};
use myrg::walk::collect_files;
use myrg::{parallel_search, process_results, Style};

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

    // 并行度按 CPU 核心数(上限 12,防止核多的小机器线程膨胀)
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
    let (had_match, search_err) =
        match process_results(&mut stdout, all_results, &re, &args, &style) {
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
