# myrg

练习用迷你版 ripgrep。从零手写,逐步逼近真实 rg 的功能,每一版只引入必要的依赖。

## 当前版本:v1 — 正则搜索 + clap 参数

```bash
# 正则匹配(默认)
cargo run -- 'qu.ck' tests/fixtures/sample.txt      # . 是元字符,命中 quick
# 字面量(v0 语义保留)
cargo run -- -F 'qu.ck' tests/fixtures/sample.txt   # . 就是点号,零匹配
# 忽略大小写
cargo run -- -i 'quick' tests/fixtures/sample.txt   # QUICK 也命中
```

### v1 能力
- 正则匹配(regex crate,与 rg 同源的 Rust regex 引擎)
- `-F` 固定字符串(regex::escape 实现,一条代码路径两种语义)
- `-i` 忽略大小写(RegexBuilder::case_insensitive)
- clap 参数解析:--help/--version 自动生成,`try_parse` 接管错误路径,
  退出码保持 rg 约定(0/1/2)
- 非法正则明确报错退出 2(fail fast,编译一次处处复用)
- 与真 rg 的正则输出逐字节一致(验收用例⑭)

### 已知局限(后续版本的靶子)
- 不支持目录递归,传目录报错(→ v2)
- 单线程(→ v3)
- **Broken pipe**:管道下游提前关闭时 panic(Rust 默认忽略 SIGPIPE)→ 修复
- 无行号开关、无上下文、无颜色、无 -o/-l/-c(→ v4)
- 不感知 .gitignore(→ v5)

## 测试

三层验证体系:

```bash
cargo test                  # 单元测试(10 个):内部函数逻辑,纯内存
./tests/acceptance.sh       # 验收测试(36 项):命令行外部行为 + 与真 rg 对照
cargo install --path .      # 安装为全局命令后,还可日常实战检验
```

推进方式 = 验收驱动:先给 acceptance.sh 追加用例(跑红)→ 写实现 → 跑绿。

## 路线图

| 版本 | 功能 | 新引入 | 学习点 | 状态 |
|---|---|---|---|---|
| v0 ✅ | 字面量搜索、退出码 | 无 | BufRead、迭代器、错误处理、所有权 | 已提交 |
| v1 ✅ | 正则、-F/-i、clap | regex、clap | 外部 crate、derive 宏、try_parse 错误接管 | 已完成 |
| v2 | 目录递归 | walkdir | Path、filter_entry、遍历错误处理 | |
| v3 | 并行搜索 | 无 | thread、Arc、channel | |
| v4 | 行号/上下文/颜色 | owo-colors | 参数设计、ANSI | |
| v5 | gitignore、--json | ignore、serde | 配置、序列化 | |

