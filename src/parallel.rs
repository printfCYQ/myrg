//! 多线程并行调度(v3)。
//!
//! 策略 = 切块分发(chunked fan-out):
//!   - 把文件列表均分成若干块(块数 = min(workers, 文件数)),
//!     每块一个 `thread::scope` 线程,线程内逐个文件"打开+匹配"
//!   - thread::scope 保证:scope 结束时所有线程必然 join —— 不需要
//!     'static,线程可以安全借用外部的 &Regex(Regex 实现了 Sync)
//!   - 各块结果按块顺序拼接 → 输出顺序 = targets 顺序,确定性
//!
//! 取舍:不做动态任务队列(如 crossbeam 的 job stealing),切块实现
//! 简单、零额外依赖;块内顺序执行"逐行匹配"这一真正热点,负载均衡已够用。

use std::io;
use std::path::PathBuf;
use std::thread;

use regex::Regex;

use crate::search::{search_one_file, FileMatches};

/// 并行搜索:把 targets 切块分给多个线程,
/// 返回 (路径, 结果) 列表,顺序与 targets 完全一致。
pub fn parallel_search(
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::build_regex;
    use crate::walk::collect_files;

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
}
