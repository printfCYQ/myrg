//! 目录遍历:决定"哪些文件值得搜"。
//!
//! v5:walkdir → ignore crate。
//! ignore crate 与 rg 使用同一套规则引擎:
//!   - .gitignore / .ignore / 全局 gitignore / .git/info/exclude
//!   - 默认只在 git 仓库里生效(与 rg 的 --no-require-git 默认一致)
//!   - 隐藏项跳过(crate 默认,与我们的 filter_entry 双保险)

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use ignore::WalkBuilder;

/// 判断文件名是否为隐藏项(以 . 开头)。
/// 非 UTF-8 名字(to_str 为 None)按隐藏处理 —— 从简。
fn is_hidden_name(name: &OsStr) -> bool {
    name.to_str().map(|s| s.starts_with('.')).unwrap_or(false)
}

/// 收集待搜索的文件列表。
/// 显式指定的文件直接返回(隐藏文件显式传也搜,与 rg 一致);
/// 目录则递归收集所有普通文件,跳过隐藏项。
///
/// filter_entry 的 depth == 0 豁免是 v3 的重要修复:
/// walkdir/ignore 对根 "." 的 file_name() 会 fallback 成 "." 本身,
/// 不做豁免会把整棵树滤空(`myrg foo .` 曾因此输出 0 行)。
/// 根路径是用户显式给的 —— 显式指定就不该被名字猜测拦下。
pub fn collect_files(path: &Path) -> Vec<PathBuf> {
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

#[cfg(test)]
mod tests {
    use super::*;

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

        assert!(names.contains(&"visible.txt".to_string()));
        assert!(names.contains(&"nested.txt".to_string()));
        assert!(!names.contains(&"secret.txt".to_string()));
        assert!(!names.contains(&".dotfile".to_string()));

        std::fs::remove_dir_all(&base).unwrap();
    }
}
