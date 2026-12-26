//! myrg 库入口 —— 从零手写的迷你 ripgrep(v5 完整版)。
//!
//! 为什么有 lib.rs?
//!   拆分前是纯 bin crate,`tests/*.rs` 里的集成测试**无法 import** 内部函数;
//!   拆出 lib 后,集成测试可以直接 `use myrg::xxx` —— 这是 cargo 的
//!   标准 lib + bin 结构,真实 rg 仓库也是同样的组织方式。
//!
//! 模块划分(按职责域,每个文件回答一个问题):
//!   - args.rs    命令行参数与渲染样式长什么样?
//!   - search.rs  单个文件怎么读、怎么匹配?
//!   - walk.rs    目录里有哪些文件值得搜?
//!   - parallel.rs 怎么把文件分给多个线程?
//!   - render.rs  结果怎么渲染成输出(含上下文/颜色/JSON)?
//!   - main.rs    把上面的一切编排起来(bin 薄壳)
//!
//! 可见性说明:跨模块使用的函数/类型才 `pub`;
//! 内部辅助(read_lines、is_hidden_name、emit、ANSI 常量)保持私有
//! —— 哪些该公开本身就是拆分练习的核心思考。

pub mod args;
pub mod parallel;
pub mod render;
pub mod search;
pub mod walk;

// 库对外的主要 API:集成测试与未来的调用方从这里 import
pub use args::{Args, ColorWhen, Style};
pub use parallel::parallel_search;
pub use render::{context_ranges, process_results};
pub use search::{build_regex, search_lines, search_one_file, FileMatches};
pub use walk::collect_files;
