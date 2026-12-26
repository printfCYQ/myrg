# myrg

练习用迷你版 ripgrep。从零手写,逐步逼近真实 rg 的功能,每一版只引入必要的依赖。

## 当前版本:v4 — 上下文 / -o / 颜色 / broken pipe

```bash
myrg -C 2 'fn main' .            # 前后 2 行上下文,相邻窗口合并,块间 "--"
myrg -o 'unwrap_or\w*' file.rs   # 只输出匹配片段
myrg -N 'quick' file.txt         # 不显示行号
myrg --color=always ... | less   # 管道里强制颜色(auto 默认检测终端)
```

### v4 能力
- `-A/-B/-C <N>` 上下文:命中行 `file:line:text`、上下文行 `file-line-text`、
  不相邻块之间 `--` 分隔(含文件之间)—— 与 rg 格式逐字节对齐
- `-o` 只输出匹配片段(每个匹配一行)
- `-N` 关闭行号;`--color auto/always/never`(手写 ANSI,auto 检测终端)
- **Broken pipe 修复**:输出统一走 writeln! 检查错误,`myrg | head` 不再 panic,
  安静退出 0(Rust 默认忽略 SIGPIPE 是旧版 panic 的根源)
- 架构:worker 只返回数据(FileMatches:命中行号 + 全文件行),
  渲染集中在主线程 process_results —— 输出错误可捕获、渲染可测试

### 已知局限(后续版本的靶子)
- **不感知 .gitignore**:会搜 target/ 等构建目录(→ v5 `ignore` crate)
- 无 -l/-c/--json 等机器友好输出(→ v5)

## 测试

三层验证体系:

```bash
cargo test                  # 单元测试(22 个):内部函数逻辑
./tests/acceptance.sh       # 验收测试(55 项):命令行外部行为 + 与真 rg 对照
cargo install --path .      # 安装为全局命令后,还可日常实战检验
```

推进方式 = 验收驱动:先给 acceptance.sh 追加用例(跑红)→ 写实现 → 跑绿。

## 路线图

| 版本 | 功能 | 新引入 | 学习点 | 状态 |
|---|---|---|---|---|
| v0 ✅ | 字面量搜索、退出码 | 无 | BufRead、迭代器、错误处理、所有权 | 已提交 |
| v1 ✅ | 正则、-F/-i、clap | regex、clap | 外部 crate、derive 宏、try_parse 错误接管 | 已推送(beb4ab7) |
| v2 ✅ | 目录递归、隐藏/二进制跳过 | walkdir | Path、filter_entry、NUL 检测、InvalidData 处理 | 已推送(ea34a62) |
| v3 ✅ | 多线程并行 | 无 | thread::scope、chunked fan-out、根条目豁免 | 已推送(0cf6142) |
| v4 ✅ | 上下文、-o、颜色、broken pipe 修复 | 无 | 行缓冲重构、ANSI、tty 检测、输出错误捕获 | 已完成 |
| v2 | 目录递归 | walkdir | Path、filter_entry、遍历错误处理 | |
| v3 | 并行搜索 | 无 | thread、Arc、channel | |
| v4 | 行号/上下文/颜色 | owo-colors | 参数设计、ANSI | |
| v5 | gitignore、--json | ignore、serde | 配置、序列化 | |

