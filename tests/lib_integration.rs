//! 拆分后的红利证明:集成测试可以直接 import 库函数。
//! 拆分前(bin-only crate)这样的测试根本写不出来 ——
//! cargo 的集成测试只能链接 lib crate,不能链接 bin。

use myrg::{build_regex, collect_files, search_lines};

#[test]
fn library_is_importable_from_outside() {
    // 纯函数搜索:库的核心能力从外部直接可用
    let re = build_regex("qu.ck", false, false).unwrap();
    let lines: Vec<String> = vec!["quick".into(), "quack".into(), "qqck".into()];
    assert_eq!(search_lines(&re, &lines), vec![1, 2]);
}

#[test]
fn collect_files_works_from_outside() {
    // 目录收集同样可以直接调用
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let base = std::env::temp_dir().join(format!("myrg_integration_{nanos}"));
    std::fs::create_dir_all(&base).unwrap();
    std::fs::write(base.join("a.txt"), "x").unwrap();

    let files = collect_files(&base);
    assert_eq!(files.len(), 1);

    std::fs::remove_dir_all(&base).unwrap();
}
