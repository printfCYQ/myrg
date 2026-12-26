# myrg

练习用迷你版 ripgrep。从零手写,逐步逼近真实 rg 的功能,每一版只引入必要的依赖。

## 当前版本:v5 — gitignore 感知 + -l/-c + --json(完整版)

```bash
myrg 'fn main' ~/CYQ/rust/rust-play     # 自动尊重各子项目的 .gitignore,不搜 target/
myrg -l 'unwrap_or' .                   # 只列命中文件名
myrg -c 'TODO' .                        # 每文件计数 file:count
myrg --json 'error' . | jq              # JSON lines,机器可读
```

### 全部能力(v0 → v5 累积)
- 正则搜索(regex,与 rg 同源引擎);`-F` 字面量、`-i` 忽略大小写
- 目录递归;跳过隐藏项;NUL 二进制检测;无效 UTF-8 静默跳过
- 多线程并行(thread::scope 切块分发),输出顺序确定
- `-A/-B/-C` 上下文、`-o` 提取片段、`-N` 关行号、`--color auto/always/never`
- `-l` 只列文件、`-c` 每文件计数、`--json` JSON lines
- Broken pipe 安全(`myrg | head` 不 panic);退出码 0/1/2 与 rg 约定一致
- 实战:rust-play 全目录与真 rg 输出 diff 为 0,耗时 0.25s vs rg 0.30s

## 源码结构(v6 重构:lib + 模块化)

```
src/
├── main.rs      97 行  bin 薄壳:编排、退出码、BrokenPipe 特赦
├── lib.rs       31 行  模块声明 + 对外 API(pub use)
├── args.rs     224 行  Args / ColorWhen / Style / ANSI 常量
├── search.rs   185 行  build_regex / read_lines / search_lines / FileMatches
├── walk.rs      78 行  collect_files(ignore crate,gitignore 感知)
├── parallel.rs  94 行  parallel_search(thread::scope 切块分发)
└── render.rs   240 行  process_results / context_ranges / -l -c --json 分支
tests/
├── acceptance.sh       61 项端到端验收
└── lib_integration.rs  集成测试(拆分红利:可直接 use myrg::xxx)
```

拆分动机:① bin-only crate 无法被集成测试 import,拆出 lib.rs 解锁;
② 844 行单文件已出现 6 个清晰职责域,顺着结构切;
③ 模块可见性(哪些 pub)是 Rust 必修课。行为零漂移:61 项验收全绿。

## 测试

```bash
cargo test                  # 单元测试(22 个):内部函数逻辑
./tests/acceptance.sh       # 验收测试(61 项):命令行外部行为 + 与真 rg 对照
cargo install --path .      # 安装为全局命令后,还可日常实战检验
```

推进方式 = 验收驱动:先给 acceptance.sh 追加用例(跑红)→ 写实现 → 跑绿。

## 路线图(全部完成)

| 版本 | 功能 | 新引入 | 学习点 | 提交 |
|---|---|---|---|---|
| v0 ✅ | 字面量搜索、退出码 | 无 | BufRead、迭代器、错误处理、所有权 | 71f6810 |
| v1 ✅ | 正则、-F/-i、clap | regex、clap | derive 宏、try_parse 错误接管 | beb4ab7 |
| v2 ✅ | 目录递归、隐藏/二进制跳过 | walkdir | filter_entry、NUL 检测、InvalidData 处理 | ea34a62 |
| v3 ✅ | 多线程并行 | 无 | thread::scope、切块分发、根条目豁免 | 0cf6142 |
| v4 ✅ | 上下文、-o、颜色、broken pipe 修复 | 无 | 行缓冲重构、ANSI、tty 检测、输出错误捕获 | a1cd531 |
| v5 ✅ | gitignore、-l/-c、--json | ignore、serde、serde_json | 规则引擎复用、JSON lines 序列化 | 最终版 |
