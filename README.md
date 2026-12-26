# myrg

练习用迷你版 ripgrep。从零手写,逐步逼近真实 rg 的功能,每一版只引入必要的依赖。

## 当前版本:v3 — 多线程并行

```bash
# 并行搜索(线程数 = CPU 核心数,上限 12),行为与 v2 完全一致
myrg 'fn \w+\(' ~/CYQ/rust/rust-play
```

### v3 能力
- 文件列表切块分发(chunked fan-out):每块一个 `thread::scope` 线程并行搜索
- **输出顺序确定性**:结果按块顺序合并,与单线程版逐字节一致(验收⑳)
- 修复实战 bug:搜当前目录 `.` 时 walkdir 根条目 file_name fallback 成 "."
  被 is_hidden 误杀 → 整棵树滤空(验收㉒;根条目 depth==0 豁免隐藏过滤)
- 单文件搜索逻辑抽取为 `search_one_file`,单线程/并行共享同一行为
  (含无效 UTF-8 静默跳过的统一收口)

### 性能实测(rust-play 全目录,数千文件)
- 冷缓存 0.81s → 热缓存 0.01s(并行 + FS 缓存)
- 与 rg(0.34s)同量级;差异主要来自 rg 的 gitignore 感知(v5 范围)

### 已知局限(后续版本的靶子)
- **不感知 .gitignore**:会搜 target/ 等构建目录,浪费且慢(→ v5 `ignore` crate)
- **Broken pipe**:管道下游提前关闭时 panic(Rust 默认忽略 SIGPIPE)→ v4 修复
- 无上下文、无颜色、无 -o/-l/-c(→ v4/v5)

## 测试

三层验证体系:

```bash
cargo test                  # 单元测试(15 个):内部函数逻辑,纯内存/临时目录
./tests/acceptance.sh       # 验收测试(49 项):命令行外部行为 + 与真 rg 对照
cargo install --path .      # 安装为全局命令后,还可日常实战检验
```

推进方式 = 验收驱动:先给 acceptance.sh 追加用例(跑红)→ 写实现 → 跑绿。

## 路线图

| 版本 | 功能 | 新引入 | 学习点 | 状态 |
|---|---|---|---|---|
| v0 ✅ | 字面量搜索、退出码 | 无 | BufRead、迭代器、错误处理、所有权 | 已提交 |
| v1 ✅ | 正则、-F/-i、clap | regex、clap | 外部 crate、derive 宏、try_parse 错误接管 | 已推送(beb4ab7) |
| v2 ✅ | 目录递归、隐藏/二进制跳过 | walkdir | Path、filter_entry、NUL 检测、InvalidData 处理 | 已推送(ea34a62) |
| v3 ✅ | 多线程并行 | 无 | thread::scope、chunked fan-out、根条目豁免 | 已完成 |
| v2 | 目录递归 | walkdir | Path、filter_entry、遍历错误处理 | |
| v3 | 并行搜索 | 无 | thread、Arc、channel | |
| v4 | 行号/上下文/颜色 | owo-colors | 参数设计、ANSI | |
| v5 | gitignore、--json | ignore、serde | 配置、序列化 | |

