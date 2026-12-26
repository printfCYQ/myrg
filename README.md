# myrg

练习用迷你版 ripgrep。从零手写,逐步逼近真实 rg 的功能,每一版只引入必要的依赖。

## 当前版本:v2 — 目录递归

```bash
# 递归搜索目录(自动跳过隐藏项和二进制文件)
cargo run -- 'qu.ck' tests/fixtures/
myrg partial_cmp ~/CYQ/rust/rust-play       # 全局安装后,搜任意项目
```

### v2 能力
- 目录递归(walkdir,sort_by_file_name 保证输出顺序确定)
- 跳过隐藏文件/目录(.git、.hidden 等以 . 开头的名字;显式指定的隐藏文件仍搜)
- 二进制检测:行中出现 NUL 字节 → 静默放弃整个文件(rg 同款行为)
- 无效 UTF-8(无 NUL):静默跳过 —— 实战发现 target/ 编译产物会引发报错洪水,
  与"跳过二进制"同一哲学处理(rg 是 lossy 继续搜,此处有意做了不同选择)
- 与真 rg 的目录递归输出一致(验收用例⑯,集合对照)

### 已知局限(后续版本的靶子)
- **不感知 .gitignore**:会搜 target/ 等构建目录,浪费且慢(→ v5 `ignore` crate)
- 单线程,大目录慢(→ v3)
- **Broken pipe**:管道下游提前关闭时 panic(Rust 默认忽略 SIGPIPE)→ v4 修复
- 无行号开关、无上下文、无颜色、无 -o/-l/-c(→ v4)

## 测试

三层验证体系:

```bash
cargo test                  # 单元测试(13 个):内部函数逻辑,纯内存
./tests/acceptance.sh       # 验收测试(43 项):命令行外部行为 + 与真 rg 对照
cargo install --path .      # 安装为全局命令后,还可日常实战检验
```

推进方式 = 验收驱动:先给 acceptance.sh 追加用例(跑红)→ 写实现 → 跑绿。

## 路线图

| 版本 | 功能 | 新引入 | 学习点 | 状态 |
|---|---|---|---|---|
| v0 ✅ | 字面量搜索、退出码 | 无 | BufRead、迭代器、错误处理、所有权 | 已提交 |
| v1 ✅ | 正则、-F/-i、clap | regex、clap | 外部 crate、derive 宏、try_parse 错误接管 | 已推送(beb4ab7) |
| v2 ✅ | 目录递归、隐藏/二进制跳过 | walkdir | Path、filter_entry、NUL 检测、InvalidData 处理 | 已完成 |
| v2 | 目录递归 | walkdir | Path、filter_entry、遍历错误处理 | |
| v3 | 并行搜索 | 无 | thread、Arc、channel | |
| v4 | 行号/上下文/颜色 | owo-colors | 参数设计、ANSI | |
| v5 | gitignore、--json | ignore、serde | 配置、序列化 | |

