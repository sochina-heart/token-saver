# 已内置的压缩器

针对 Bash 命令输出。code mode 的 `exec` 会先抽出单条 `exec_command` 或可识别的 MCP 远程 shell 命令，再走同一套压缩器。单一生产者直接压缩；`cd <dir> &&`、环境变量赋值、`timeout`、`sudo`、`env`、`nice`、`nohup` 前缀可以保留。常量赋值后的间接调用（如 `M=git && "$M" log`）和单命令 `for` 循环会按内层命令匹配。带 `rtk` 前缀（或复合命令任一段以 `rtk` 开头）的命令整段透传，不二次压缩 rtk 的输出。用 `echo` 或 `printf '%s\n'` 输出的安全分隔标记（以至少三个 `-`、`=` 或 `#` 开头，或 `-- 标签 --` 形式，可带中文标签，例如 `---`、`===`、`====`、`===GBK2`、`### 确认要点`、`-- xxx --`）的复合命令会按分隔线切开。标记之间若只有一条命令，该段分别匹配压缩器；若同一区间里有多条连续命令，该段保持混合输出，只按未匹配规则清理。分隔线原样拼回；输出中找不到对应分隔线或标记数量对不上时整段透传（级别 3/4 仍按未匹配规则清理）。

- `git status`（跳过 `--porcelain` / `-s` / `-sb` / `-z` 等机器可读格式，以及 `-v` / `--verbose` 带 diff 的输出；`--ignored` 的忽略文件和 `--show-stash` 的 stash 提示保持原分类）
- `git diff`、`git show`。`git show` 只有在输出是 unified diff 时才按 diff 规则压缩；`git show HEAD:path` 这类 blob 内容保持原文。`--stat` / `--numstat` / `--shortstat` / `--name-only` / `--name-status` / `--summary` / `--raw` / `--dirstat` 这类文件列表和变更统计保持原文，级别 3/4 也不截断
- `git log`（`--oneline` 与完整 log；有 `-n` / `--max-count` 时按该上限保留；`-p` / `--patch` 按 diff 规则处理。`--stat` / `--numstat` / `--shortstat` / `--name-only` / `--name-status` / `--summary` / `--raw` / `--dirstat` 保持原文，级别 3/4 也不截断）
- `git branch`、`git reflog`、`git stash list`
- `ls`（短列表、`-l`、`-R`）
- `grep` / `rg`
- `find`：多种扩展名时按文件数从多到少排列；计数相同时按扩展名升序。超出当前级别上限时截掉排在后面的扩展名，同一输入在不同进程里得到相同字节
- `tree`
- `mvn` / `mvnw`、`mvnd`、`gradle` / `gradlew`
- `cargo test` / `build` / `check` / `clippy` / `nextest`
- `pytest`、`go test` / `go build`
- JS 测试、前端构建和包安装
- `make`、`ruff check`、`mypy`、`tsc`、`eslint`、`biome`、`golangci-lint run`。`ruff --config pyproject.toml check`、`ruff src` 这类省略 `check` 的写法，以及 `golangci-lint --config .golangci.yml run` 仍按检查输出压缩；`ruff format`、`golangci-lint version`、`ruff check --output-format json`、`eslint -f json` 保持透传
- `pip install`、`uv pip install`、`uv sync`
- `journalctl`、`systemctl status` / `list-units`、`docker` / `podman`、`ps`、日志型 `tail`。`systemctl -H user@host status`、`docker -H unix:///var/run/docker.sock build`、`docker compose -f docker-compose.yml ps` 这类带取值全局参数的写法仍按对应子命令匹配
- `cargo tree`、`pnpm` / `npm` / `yarn` 的 `list` / `ls` / `outdated`
- `gh pr` / `issue` / `run`、`glab mr` / `ci` / `issue`（`--json` 透传）
- `curl` / `wget`：默认去掉响应头并保留正文；`-I` / `-i` / `-v` 等要看响应头时透传
- `df`、`du`、`kubectl get` / `logs` / `describe`、`tasklist`
- 普通 `diff`、`wc`、`ast-grep`（`--json` 透传）
- `playwright test`、`python -m unittest`、`phpunit`、`pest`、`rspec`、`ctest`、`tox`。`npx playwright test` 仍按 `playwright test` 匹配；`playwright install`、`playwright codegen` 保持透传。`vendor/bin/phpunit`、`php vendor/bin/phpunit`、`php -d memory_limit=1G vendor/bin/pest` 这类 Composer 启动方式也按 `phpunit` / `pest` 匹配
- `dotnet build` / `test` / `restore`、`cmake --build`、`ninja`、`sbt`、`mix compile` / `test`
- `prettier`、`prisma`
- `poetry install` / `sync` / `update`，以及 `poetry run` 后的内层命令，例如 `poetry run pytest`。`poetry -C /tmp run pytest`、`uv --directory /tmp run pytest`、`uv run --frozen pytest`、`uv run -m pytest`、`python3.13 -m pytest` 也按内层命令匹配

## 复合命令分段压缩

当复合命令用 `echo` 输出安全分隔标记时，token-saver 会：

- 按顶层 `;` / `&&` / `||` / 换行拆出命令段，用安全分隔标记分组；`cd <dir> &&` 前缀并入后续命令
- 分隔标记是 `echo` 或 `printf '%s\n'` 后的单个安全字面量：以至少三个 `-`、`=` 或 `#` 开头，或 `-- 标签 --` 形式，后面可跟字母、数字、空格、中文、`_`、`.`、`:`、`-`、`=`、`#`。`---`、`===`、`====`、`===GBK2`、`--- repo status`、`=== OPS ===`、`### 确认要点`、`-- xxx --` 都算；`echo playwright`、带变量或命令替换的 `echo` 不算
- 按输出中独立的 marker 行切开输出，标记数量和顺序必须对得上
- 标记之间只有一条命令时，该段单独复用对应压缩器并沿用当前压缩级别；同一区间有多条连续命令时，该段不二次切分，只按未匹配规则清理
- 文件读取段（`cat` / `sed` / `nl` / `head` 等）保持原文；混合段里只要含文件读取，该段也保持原文。分隔线原样拼回
- 标记缺失、数量或顺序不匹配，以及命令替换、子 shell、花括号、heredoc、后台 `&`、续行等无法可靠切分时整段透传；单段压缩器报错或结果变长时仅该段回退原文，最终不会比原文更长
- 统计中的 `compactor` 记为 `compound`

示例：`git status; echo ---; ls -la` 的输出会按 `---` 切成两段，分别走 `git_status` 与 `ls` 压缩器。`git status; echo ===GBK2; ls -la` 同样按 `===GBK2` 切开。`git status; echo ---; ls -la; pwd` 也会按 `---` 切开，但后一段是 `ls` 与 `pwd` 的混合输出，不再按 `ls` 压缩器处理。

压缩器返回错误或发生 panic 时回退原文并继续处理请求，统计中 `compactor` 记为 `<compactor>/error`（复合命令单段 panic 只回退该段原文）。压缩结果比原始输出更长，或节省不足 16 字符时，会放弃改写并原样返回（后者统计中 `compactor` 记为 `below_threshold`）。各级共用同一套匹配和压缩器，只调整保留上限；后续新增命令压缩器按自己的默认上限调用 `Context::limit`，不必改一张全局阈值表。

请求里只要有工具输出被改写，代理只替换对应的 `output` / `content` 字段，其余 JSON 字节保持原样，避免整包重排键顺序。级别 3/4 的未匹配清理只作用于 Bash 日志；`exec` 抽不出命令、普通 MCP 业务结果和文件正文继续透传。未匹配且整体为合法 JSON 的 Bash 输出会去掉结构空白，数字和字符串原文保持不变；级别 4 下若仍超过字符阈值且正文是数组，会按元素做 head/tail 省略，结果仍可被 JSON 解析。命令要求 JSON 或输出看起来像 JSON、但正文无法解析时，改走未匹配清理；级别 4 下超长半截 JSON 会按字符截断并留下省略标记。YAML 输出保持透传。

发行版本号写在仓库根目录的 `VERSION` 文件中，格式为 `YYYY.MM.DD.HH.MM.SS`。`--version` 和 `GET /health` 都使用这个版本号。

尚未实现的 P2 命令与后续实施顺序见 [命令覆盖需求](../requirements-command-coverage.md)，复合命令分段压缩需求与实现记录见 [复合命令分段压缩](../plans/2026-12-25-compound-command-compaction.md)，带标记但含连续命令的切分见 [带标记复合命令的连续命令段](../plans/2026-12-29-compound-trailing-commands.md)。

---

返回 [文档索引](../README.md) · [项目 README](../../README.md)
