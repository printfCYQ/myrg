# myrg

练习用迷你版 ripgrep。从零手写,逐步逼近真实 rg 的功能,每一版只引入必要的依赖。

## 当前版本:v0 — 字面量单文件搜索

```bash
# 编译并运行
cargo run -- <pattern> <file> [file...]

# 示例
cargo run -- quick tests/fixtures/sample.txt
```

### v0 能力
- 字面量子字符串匹配(等价 `rg -F`)
- 支持多个文件;单个文件出错不中断,继续搜剩下的
- 输出格式 `file:line:text`,与 grep/rg 一致
- 退出码:0 有匹配 / 1 无匹配 / 2 出错(与 rg 惯例一致)

### 已知局限(后续版本的靶子)
- 不支持正则(→ v1 引入 `regex`)
- 不支持目录递归(→ v2 引入 `walkdir`)
- 单线程(→ v3 `std::thread` 并行)
- 无行号开关、无上下文、无颜色(→ v4)
- 不感知 .gitignore(→ v5 引入 `ignore`)

## 测试

两层测试体系:

```bash
cargo test                  # 单元测试:内部函数逻辑,纯内存,毫秒级
./tests/acceptance.sh       # 验收测试:命令行外部行为(退出码/输出/参数解析)
```

验收脚本含 22 项断言,其中用例⑧与真 `rg -H -n -F` 输出逐字节对照。
推进到 v1~v5 时,先给脚本追加新用例(或改写旧用例,如⑦的目录边界),
再写实现 —— 验收标准先行,实现后跑全绿才算完成。

## 已知局限(v0)

- 不支持正则(→ v1)
- 不支持目录递归,传目录直接报错(→ v2)
- 单线程(→ v3)
- **Broken pipe**:管道下游提前关闭时(如 `myrg ... | head -1`)会 panic,
  因为 Rust 默认忽略 SIGPIPE,`println!` 收到 EPIPE 就崩溃。
  rg 专门处理了这个问题。→ 后续版本修复
- 无行号开关、无上下文、无颜色(→ v4)
- 不感知 .gitignore(→ v5)

## 路线图

| 版本 | 功能 | 新引入 | 学习点 |
|---|---|---|---|
| v0 ✅ | 字面量搜索、退出码 | 无 | BufRead、迭代器、错误处理 |
| v1 | 正则匹配 | regex | 外部 crate、clap |
| v2 | 目录递归 | walkdir | Path、过滤迭代器 |
| v3 | 并行搜索 | 无 | thread、Arc、channel |
| v4 | 行号/上下文/颜色 | owo-colors | 参数设计 |
| v5 | gitignore、--json | ignore、serde | 配置、序列化 |
