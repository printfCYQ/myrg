#!/usr/bin/env bash
# ============================================================================
# myrg 验收测试脚本(v0)
#
# 与单元测试(cargo test)的分工:
#   - cargo test    → 验证内部函数逻辑(find_matches),纯内存、毫秒级
#   - acceptance.sh → 验证【命令行工具的外部行为】:退出码、stdout/stderr、
#                     输出格式、参数解析 —— 也就是"用户敲命令时看到的对不对"
#
# 用法(任意目录可跑,脚本自动定位项目根):
#   ./tests/acceptance.sh
#
# 版本推进时如何使用本脚本:
#   - v0 用例钉住当前行为边界(如"传目录报错"),v2 实现递归后改写成正向断言
#   - 每个新版本往末尾追加用例;跑一遍全绿,才说明旧功能没被改坏(回归测试)
# ============================================================================
set -u   # 引用未定义变量立即报错;不用 set -e,因为失败要统计而不是中断

# ---- 定位与准备 ------------------------------------------------------------
cd "$(dirname "$0")/.." || exit 1   # 切到项目根(本脚本在 tests/ 下)
BIN="$PWD/target/debug/myrg"        # 待测二进制(绝对路径:㉒ 要 cd 出去搜 ".")
FIX="tests/fixtures/sample.txt"     # 主测试素材
FIX2="tests/fixtures/second.txt"    # 多文件用例素材

# ---- 报告与断言助手 --------------------------------------------------------
pass=0; fail=0
ok()  { printf '  \033[32m✅ PASS\033[0m  %s\n' "$1"; pass=$((pass+1)); }
bad() { printf '  \033[31m❌ FAIL\033[0m  %s\n' "$1"; fail=$((fail+1)); }

assert_exit()      { # $1=实际退出码 $2=期望退出码 $3=描述
  [ "$1" -eq "$2" ] && ok "$3" || bad "$3(退出码 $1,期望 $2)"
}
assert_contains()     { # $1=被检文本 $2=egrep 正则 $3=描述
  printf '%s' "$1" | grep -qE "$2" && ok "$3" || bad "$3(未找到:[$2])"
}
assert_not_contains() {
  printf '%s' "$1" | grep -qE "$2" && bad "$3(不应出现:[$2])" || ok "$3"
}
assert_empty()     { # $1=被检文本 $2=描述
  [ -z "$1" ] && ok "$2" || bad "$2(期望为空,实际:[$1])"
}

# ---- 编译 + 单元测试 -------------------------------------------------------
echo "── 编译 ──"
cargo build -q || { echo "编译失败,终止"; exit 1; }

echo "── 单元测试 ──"
if cargo test -q >/dev/null 2>&1; then ok "cargo test 全部通过"
else bad "cargo test 有失败(先修再继续)"; fi

echo "── v0 验收用例 ──"

# ① 基础匹配 + 大小写敏感
out=$("$BIN" quick "$FIX" 2>/dev/null); code=$?
assert_exit "$code" 0            "① 基础匹配:退出码 0"
assert_contains "$out" 'sample\.txt:1:' "① 命中第 1 行"
assert_contains "$out" 'sample\.txt:3:' "① 命中第 3 行"
assert_not_contains "$out" 'QUICK'      "① 大小写敏感:QUICK 行被跳过"

# ② 字面量匹配:点号不当通配符(对应 rg -F 语义)
out=$("$BIN" a.c "$FIX" 2>/dev/null); code=$?
lines=$(printf '%s' "$out" | grep -c .)
assert_exit "$code" 0            "② 字面量搜索:退出码 0"
assert_contains "$out" ':4:'     "② 命中第 4 行"
[ "$lines" -eq 1 ] && ok "② 恰好 1 条结果(abc/axc 类行未误匹配)" \
                    || bad "② 结果数 $lines ≠ 1"

# ③ 无匹配 → 退出码 1(不是错误!),stdout 为空
out=$("$BIN" zzz "$FIX" 2>/dev/null); code=$?
assert_exit "$code" 1            "③ 无匹配:退出码 1"
assert_empty "$out"              "③ 无匹配:stdout 为空"

# ④ 文件不存在:stderr 报错、stdout 仍出后续文件结果、退出码 2
out=$("$BIN" quick no_such.txt "$FIX" 2>/dev/null)
err=$("$BIN" quick no_such.txt "$FIX" 2>&1 >/dev/null); code=$?
assert_exit "$code" 2            "④ 文件不存在:退出码 2"
assert_contains "$err" 'no_such\.txt'   "④ stderr 报出问题文件名"
assert_contains "$err" 'No such file'   "④ stderr 报 No such file"
assert_contains "$out" 'sample\.txt:1:' "④ 不中断:第二个文件照常出结果"

# ⑤ 多文件搜索:两个文件都覆盖,且按参数顺序输出
out=$("$BIN" quick "$FIX" "$FIX2" 2>/dev/null); code=$?
assert_exit "$code" 0            "⑤ 多文件:退出码 0"
assert_contains "$out" 'second\.txt:2:' "⑤ second.txt 也被搜到"
first_line=$(printf '%s' "$out" | head -n 1)
assert_contains "$first_line" 'sample\.txt:1:' "⑤ 按参数顺序:sample 先输出"

# ⑥ 参数不足:clap 接管后,错误与用法提示由它输出(英文 Usage),退出码仍 2
err=$("$BIN" quick 2>&1 >/dev/null); code=$?
assert_exit "$code" 2            "⑥ 缺参数:退出码 2"
assert_contains "$err" 'Usage'   "⑥ clap 风格用法提示在 stderr"

# ⑦ 目录递归(v2 核心功能,v0 时这里是"报错退出"的边界断言,
#    实现递归后改写为正向断言 —— 旧用例的改写就是版本演进的刻度)
out=$("$BIN" quick tests/fixtures 2>/dev/null); code=$?
assert_exit "$code" 0            "⑦ 目录递归:退出码 0"
assert_contains "$out" 'fixtures/sample\.txt:1:' "⑦ 命中 sample.txt:1"
assert_contains "$out" 'fixtures/second\.txt:2:' "⑦ 命中 second.txt:2"
assert_not_contains "$out" 'secret'              "⑰ 隐藏目录 .hidden 被跳过"
assert_not_contains "$out" 'binary\.bin'         "⑱ 二进制文件被静默跳过"

# ⑧ 与真 rg 对照:输出逐字节一致(系统装了 rg 才跑)
#    ⚠️ 教材级发现:rg 的默认输出是【上下文自适应】的 ——
#      搜单个文件时不加 "文件名:" 前缀(继承 grep 传统);
#      stdout 进管道时连行号都省略(方便下游 wc/awk 消费);
#      终端里才显示行号。这正是它"管道原语"设计的一部分。
#    myrg v0 的选择是【固定输出】file:line:text(管道友好 + 格式恒定)。
#    所以对照时要给 rg 加 -H(强制文件名)-n(强制行号)才能逐字节对齐。
#    --no-config 用于防止 RIPGREP_CONFIG_PATH 等配置干扰结果。
if command -v rg >/dev/null 2>&1; then
  rg_out=$(rg --no-config -H -n -F quick "$FIX")
  my_out=$("$BIN" quick "$FIX" 2>/dev/null)
  [ "$my_out" = "$rg_out" ] && ok "⑧ 与 rg -H -n -F 输出逐字节一致" \
                            || bad "⑧ 与 rg 输出不一致(可跑 diff <(rg -H -n ...) <(myrg ...) 排查)"
else
  printf '  ⏭  跳过用例⑧(系统未安装 rg)\n'
fi

# ============================================================================
# 以下为 v1 新增用例(正则 + -i/-F 开关 + clap 参数)
# ============================================================================

# ⑨ 正则语义上线:. 是元字符(v0 下 qu.ck 零匹配,v1 命中 quick)
out=$("$BIN" 'qu.ck' "$FIX" 2>/dev/null); code=$?
lines=$(printf '%s' "$out" | grep -c .)
assert_exit "$code" 0            "⑨ 正则 qu.ck:退出码 0"
[ "$lines" -eq 2 ] && ok "⑨ 点号当通配符:恰好 2 行" || bad "⑨ 结果数 $lines ≠ 2"
assert_contains "$out" ':1:'     "⑨ 命中第 1 行"
assert_contains "$out" ':3:'     "⑨ 命中第 3 行"

# ⑩ 字符类 + 量词:\d{4} 匹配年份
out=$("$BIN" '\d{4}' "$FIX" 2>/dev/null); code=$?
lines=$(printf '%s' "$out" | grep -c .)
assert_exit "$code" 0            "⑩ \\d{4}:退出码 0"
assert_contains "$out" ':6:'     "⑩ 命中数字行"
[ "$lines" -eq 1 ] && ok "⑩ 恰好 1 行" || bad "⑩ 结果数 $lines ≠ 1"

# ⑪ -i 忽略大小写
out=$("$BIN" -i 'quick' "$FIX" 2>/dev/null); code=$?
lines=$(printf '%s' "$out" | grep -c .)
assert_exit "$code" 0            "⑪ -i:退出码 0"
[ "$lines" -eq 3 ] && ok "⑪ QUICK 也命中(共 3 行)" || bad "⑪ 结果数 $lines ≠ 3"

# ⑫ -F 保留 v0 字面量语义:qu.ck 按字面 5 个字符找 → 不存在
out=$("$BIN" -F 'qu.ck' "$FIX" 2>/dev/null); code=$?
assert_exit "$code" 1            "⑫ -F qu.ck:字面量不存在,退出码 1"

# ⑬ -i 与 -F 可组合
out=$("$BIN" -i -F 'quick' "$FIX" 2>/dev/null); code=$?
lines=$(printf '%s' "$out" | grep -c .)
[ "$lines" -eq 3 ] && ok "⑬ -i -F 组合:3 行" || bad "⑬ 结果数 $lines ≠ 3"

# ⑭ 与 rg 的正则搜索对照(rg 默认就是 Rust regex 语法,同源引擎)
if command -v rg >/dev/null 2>&1; then
  rg_out=$(rg --no-config -H -n 'qu.ck' "$FIX")
  my_out=$("$BIN" 'qu.ck' "$FIX" 2>/dev/null)
  [ "$my_out" = "$rg_out" ] && ok "⑭ 与 rg 正则输出逐字节一致" \
                            || bad "⑭ 与 rg 正则输出不一致"
fi

# ⑯ 目录递归与 rg 对照(两边都 sort:rg 并行遍历顺序不定,比较集合)
if command -v rg >/dev/null 2>&1; then
  rg_out=$(rg --no-config -H -n 'quick' tests/fixtures | sort)
  my_out=$("$BIN" 'quick' tests/fixtures 2>/dev/null | sort)
  [ "$my_out" = "$rg_out" ] && ok "⑯ 与 rg 目录递归输出一致" \
                            || bad "⑯ 与 rg 目录递归输出不一致"
fi

# ⑲ 无效 UTF-8(无 NUL)的文件:静默跳过,不当错误(实战中发现 target/ 的
#    编译产物会触发报错洪水,v2 补丁:与"跳过二进制"同一哲学,安静地跳过)
T=$(mktemp -d)
printf 'quick here\n' > "$T/ok.txt"
printf '\xff\xfequick\xff\n' > "$T/invalid.txt"   # 无 NUL 的非法 UTF-8
out=$("$BIN" quick "$T" 2>/dev/null); code=$?
err=$("$BIN" quick "$T" 2>&1 >/dev/null)
assert_exit "$code" 0        "⑲ 无效UTF-8文件:退出码 0(不当作错误)"
assert_empty  "$err"         "⑲ 无效UTF-8文件:stderr 无报错噪音"
assert_contains "$out" 'ok\.txt:1:' "⑲ 正常文件照常出结果"
rm -rf "$T"

# ============================================================================
# v3 用例(多线程并行):并行只改变"找得快不快",绝不改变"找什么、什么顺序"
# 这两个用例是并行的行为契约 —— 实现前后都必须全绿
# ============================================================================

# ⑳ 输出确定性:同一目录连跑两次,输出必须逐字节相同
a=$("$BIN" 'fn \w+\(' tests/fixtures 2>/dev/null)
b=$("$BIN" 'fn \w+\(' tests/fixtures 2>/dev/null)
[ "$a" = "$b" ] && ok "⑳ 两次运行输出完全一致(确定性)" || bad "⑳ 两次运行输出不同"

# ㉑ 并行正确性:60 个文件的临时目录,一半含模式 —— 不漏、不重
T=$(mktemp -d)
for i in $(seq 1 60); do
  if [ $((i % 2)) -eq 0 ]; then
    printf 'needle42 in file %d\nplain line\n' "$i" > "$T/f$i.txt"
  else
    printf 'plain file %d\n' "$i" > "$T/f$i.txt"
  fi
done
out=$("$BIN" 'needle42' "$T" 2>/dev/null); code=$?
hits=$(printf '%s' "$out" | grep -c .)
assert_exit "$code" 0  "㉑ 60 文件并行:退出码 0"
[ "$hits" -eq 30 ] && ok "㉑ 30 处命中全部找到" || bad "㉑ 结果数 $hits ≠ 30"
files_hit=$(printf '%s' "$out" | cut -d: -f1 | sort -u | grep -c .)
[ "$files_hit" -eq 30 ] && ok "㉑ 命中 30 个文件,无重复无遗漏" || bad "㉑ 文件数 $files_hit ≠ 30"
rm -rf "$T"

# ㉒ 以裸 "." 为根搜索(= 用户最常用的"搜当前目录")。
#    walkdir 对根 "." 的 file_name() fallback 成 "." 本身,
#    曾被 is_hidden(".") 误杀 → 整棵搜索树被滤空(v3 实战暴露)
T=$(mktemp -d)
printf 'rootdot hit\n' > "$T/f.txt"
out=$(cd "$T" && "$BIN" 'rootdot' . 2>/dev/null); code=$?
assert_exit "$code" 0        "㉒ 搜裸当前目录 .:退出码 0"
assert_contains "$out" 'rootdot hit' "㉒ 根条目不被隐藏过滤误杀"
rm -rf "$T"

# ============================================================================
# v4 用例(上下文 / -o / -N / 颜色 / broken pipe)
# 格式细节全部与 rg 对齐:命中行 file:line:text、上下文行 file-line-text、
# 不相邻块之间 "--" 分隔;颜色本质是 ANSI 转义码,管道里必须没有
# ============================================================================

# ㉓ -C 1 上下文:与 rg 逐行对照(含上下文行格式与 "--" 分隔符)
diff <("$BIN" -C 1 'quick' tests/fixtures | sort) \
     <(rg --no-config -H -n -C 1 'quick' tests/fixtures | sort) >/dev/null \
  && ok "㉓ -C 1 上下文与 rg 输出一致" || bad "㉓ -C 1 上下文与 rg 不一致"

# ㉔ -o 只输出匹配片段
diff <("$BIN" -o 'q\w+k' "$FIX" | sort) \
     <(rg --no-config -H -n -o 'q\w+k' "$FIX" | sort) >/dev/null \
  && ok "㉔ -o 提取与 rg 输出一致" || bad "㉔ -o 提取与 rg 不一致"

# ㉕ -N 关闭行号(路径仍在)
diff <("$BIN" -N 'quick' "$FIX" | sort) \
     <(rg --no-config -H -N 'quick' "$FIX" | sort) >/dev/null \
  && ok "㉕ -N 无行号与 rg 输出一致" || bad "㉕ -N 与 rg 不一致"

# ㉖ 颜色:--color=always 有 ANSI 码;进管道(auto)必须无 ANSI
"$BIN" --color=always 'quick' "$FIX" | grep -q $'\x1b\[' \
  && ok "㉖a --color=always 输出含 ANSI" || bad "㉖a always 模式没有颜色"
"$BIN" 'quick' "$FIX" | grep -q $'\x1b\[' \
  && bad "㉖b 管道输出不应含 ANSI" || ok "㉖b 管道自动无色(auto 生效)"

# ㉗ broken pipe:下游 head 提前关闭,旧版会 panic,修复后应安静退出 0
T=$(mktemp -d)
seq 1 3000 | while read -r n; do echo "needle line $n"; done > "$T/big.txt"
"$BIN" 'needle' "$T/big.txt" | head -1 >/dev/null
code=${PIPESTATUS[0]}
[ "$code" -eq 0 ] && ok "㉗ broken pipe:安静退出(exit 0,不再 panic)" || bad "㉗ 退出码 $code(panic?)"
rm -rf "$T"

# ============================================================================
# v5 用例(gitignore 感知 / -l / -c / --json)
# ============================================================================

# ㉘ gitignore 感知:target/ 里的命中必须被忽略(与 rg 同规则)
#    注意:rg 与 ignore crate 默认都只在 git 仓库里尊重 .gitignore,
#    所以测试目录必须 git init —— 这正是这一轮学到的行为细节
T=$(mktemp -d)
git init -q "$T" 2>/dev/null
printf 'target/\n' > "$T/.gitignore"
mkdir -p "$T/target" "$T/src"
printf 'needle in target build output\n' > "$T/target/build.rs"
printf 'needle in real source\n' > "$T/src/main.rs"
out=$("$BIN" 'needle' "$T" 2>/dev/null)
assert_contains "$out" 'src/main\.rs' "㉘ gitignore:真实源码命中"
assert_not_contains "$out" 'target/build\.rs' "㉘ gitignore:target/ 被忽略"
diff <(printf '%s' "$out" | sort) <(rg --no-config -H -n 'needle' "$T" | sort) >/dev/null \
  && ok "㉘ 与 rg 的 gitignore 行为一致" || bad "㉘ 与 rg 的 gitignore 行为不一致"
rm -rf "$T"

# ㉙ -l 只列命中文件名
diff <("$BIN" -l 'quick' tests/fixtures | sort) \
     <(rg --no-config -l 'quick' tests/fixtures | sort) >/dev/null \
  && ok "㉙ -l 与 rg 输出一致" || bad "㉙ -l 与 rg 不一致"

# ㉚ -c 每文件计数
diff <("$BIN" -c 'quick' tests/fixtures | sort) \
     <(rg --no-config -c 'quick' tests/fixtures | sort) >/dev/null \
  && ok "㉚ -c 计数与 rg 输出一致" || bad "㉚ -c 与 rg 不一致"

# ㉛ --json:每行都是含 path/line/text 的合法 JSON
if command -v python3 >/dev/null 2>&1; then
  "$BIN" --json 'quick' "$FIX" | python3 -c '
import json, sys
n = 0
for raw in sys.stdin:
    obj = json.loads(raw)
    assert set(obj) == {"path", "line", "text"}, obj
    assert isinstance(obj["line"], int)
    n += 1
assert n > 0, "至少要有一行 JSON 输出"
print("all-json-valid")' | grep -q 'all-json-valid' \
    && ok "㉛ --json 每行合法且字段齐全" || bad "㉛ --json 输出不合法"
else
  "$BIN" --json 'quick' "$FIX" | grep -q '"line"' \
    && ok "㉛ --json 含字段(无 python3,未做严格校验)" || bad "㉛ --json 无输出"
fi

# ⑮ 非法正则 → 明确报错,退出码 2
err=$("$BIN" '[' "$FIX" 2>&1 >/dev/null); code=$?
assert_exit "$code" 2            "⑮ 非法正则:退出码 2"
assert_contains "$err" "非法"     "⑮ 报出非法正则错误"

# ---- 总结 ------------------------------------------------------------------
echo
if [ "$fail" -eq 0 ]; then
  printf '\033[32m══ 全部通过:%d 项 ══\033[0m\n' "$pass"
  exit 0
else
  printf '\033[31m══ %d 项通过,%d 项失败 ══\033[0m\n' "$pass" "$fail"
  exit 1
fi
