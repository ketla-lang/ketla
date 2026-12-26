# Ketla TextMate Bundle（JetBrains）

这个目录提供一个可直接安装到 JetBrains IDE（RustRover、IntelliJ IDEA 等）的 TextMate bundle，用于 `.ketla` 文件的语法高亮、注释切换、折叠和代码片段。

## 安装

1. 打开 `Settings / Preferences` → `Editor` → `TextMate Bundles`。
2. 点击 `+`，选择本目录下的 `Ketla.tmbundle` 文件夹（也可以把整个文件夹压缩成 `.zip` 后再选择压缩包）。
3. 点击 `Apply`。
4. 打开一个 `.ketla` 文件查看高亮效果。

如果设置里没有 `TextMate Bundles` 页面，请在 `Plugins` 中确认已启用 JetBrains 自带的 TextMate Bundles 插件。

如果 `.ketla` 文件没有自动关联到 Ketla：

- 打开 `Settings / Preferences` → `Editor` → `File Types`；
- 在文件类型列表中找到 `Ketla`（TextMate bundle 导入后会出现），或在 `TextMate` 类型下添加 `*.ketla`；
- 应用后重新打开文件。

## 包含内容

- `Syntaxes/Ketla.tmLanguage`：语法高亮规则。关键字、原始类型、修饰符、`me`/`cuin`/`super`、布尔字面量、带 `B`/`S`/`I`/`L`/`F`/`D` 后缀的数字、字符串与转义、单行/块注释、`import` 路径、函数声明与调用、方法调用、字段访问、类型名和泛型类型参数。
- `Preferences/Ketla.tmPreferences`：注释切换（`//` 与 `/* */`）、`{}` 折叠和缩进匹配模式。
- `Snippets/*.tmSnippet`：常用片段，触发词如下：

| 触发词 | 内容 |
|---|---|
| `main` | `byte main { ... }` 入口块和 `OutputPrintStream` import |
| `class` | 普通类块 |
| `ctor` | 构造器 `new ... init (me result)` |
| `method` | 实例方法 |
| `static` | 静态方法 |
| `field` | 实例字段 |
| `interface` | 接口声明 |
| `gen` | 泛型方法 |
| `println` | `OutputPrintStream.instance().println(...)` |

## 维护

语法中的关键字、类型和数字后缀应与 [src/lexer.rs](../../src/lexer.rs) 保持一致。语言词法发生变化时，更新 `Syntaxes/Ketla.tmLanguage` 中对应的正则即可。

JetBrains 在 Linux 上按小写文件名查找 `info.plist`；不要把它改成 `Info.plist`，否则会提示无法读取捆绑包。

这个 bundle 只负责词法/TextMate 级别的高亮与片段，不包含 LSP、语义高亮、跳转或补全。
