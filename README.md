# Ketla

Ketla 是一门静态类型、面向对象、AOT 编译的命令式语言。它使用 Java 风格的骨架和 Rust 风格的简短关键字（`pub`、`svi`、`prt`、`stic`、`inst`、`fd`、`fn`、`gen`、`me`、`cuin`），当前实现已完成 M0、M1，以及 M2 的继承/抽象类/接口、泛型类、泛型接口、泛型方法、接口泛型方法、`Object` 根类型、方法重载、静态字段和数组类型；构造器重载、静态字段初始化表达式等仍在进行中。

## 快速开始

需要 Rust 工具链；目标平台是 x86-64 Linux。生成结果是静态 ELF 可执行文件，不依赖 `cc`、`ld` 或 libc。

```sh
cargo run -- run examples/hello
cargo run -- run examples/classes
cargo run -- build examples/hello -o hello
./hello
```

`run` 编译后立即运行；`build` 只产出原生可执行文件。项目是一个包含唯一 `Main.ketla` 的目录；其他 `.ketla` 文件是普通类或接口文件。

## 当前能力（M0 + M1 + M2 部分）

- 项目扫描和唯一 `Main` 规则；
- `byte main { ... }` 入口块；
- 静态类型、`var` 局部推断、全部数值类型及其字面量后缀（`B`/`S`/`I`/`L`/`F`/`D`）；
- 算术、比较、逻辑、赋值；
- `if`/`else`、`while`、`for (cond, step)`、`return`；
- 普通类 `class { ... }`、实例字段、实例/静态方法、`pub`/`svi`/`prt` 可见性；
- 静态字段 `fd stic`：零初始化，通过类名读写，不属于实例布局；
- 方法重载：实例方法、静态方法、接口方法按参数类型重载；支持子类重载、`super` 分派和数值实参的精确/拓宽选择；
- 数组类型 `[T]`：创建 `[T, LEN]:[...]`、填充 `[T, LEN]:(index -> { ... return value })`、`arr[index]` 访问和只读 `arr.length`；
- 单继承、`abs class`、抽象方法、`svi` 可见性、`super.new`/`super.method` 和实例方法虚分派；
- `Object` 对象根类型：所有类和接口引用都隐式继承/上转为 `Object`，`Object` 提供 `toString`、`equals`、`hashCode` 和 final 的 `getClass`；
- `Class` 运行期类型对象：每个类有唯一的 `Class` 单例，`getClass` 返回它，`Class` 当前提供 `getName()`；
- 接口文件 `interface { ... }`、单类多接口实现、接口类型字段/参数/返回值，以及接口泛型方法；
- 泛型类/接口 `class gen<T>`、`interface gen<T>`、`Box<int>` 类型实参、泛型继承与接口实现；
- 方法级泛型 `gen<T>`、从实参推断类型参数，以及单态化生成具体机器码函数；
- 构造器 `new`、`init` 实例参数、隐式无参构造器和全路径字段初始化检查；
- `me` 类型与只在实例方法中可用的 `cuin`；
- 用户类 import、目录包解析和同包类型引用；
- `native` 方法声明和编译器 native 注册表（当前覆盖标准输出、标准错误和 `Object` 的运行时方法）；
- KDK 源码标准库加载：`kdk/ketla/**/*.ketla`、来源标记、`ketla.*` 仅 KDK 可定义；包含 `ketla.lang.Object`、`ketla.lang.Class`、`ketla.std.lang.Math`、`ketla.std.sys.io.PrintStream`、`ketla.std.sys.io.OutputPrintStream` 和 `ketla.std.sys.io.ErrputPrintStream`；
- 直接生成 x86-64 Linux 静态 ELF 的 AOT 编译（不依赖 `cc`、`ld` 或 libc）；
- 带位置的编译错误，以及包含类/方法/构造器名称的运行时错误栈。

泛型构造器的类型实参目前从期望类型推断，例如 `Box<int> b = Box.new(0)`；尚不支持从构造器实参独立推断 `var b = Box.new(0)`、泛型类静态方法调用、方法泛型参数作为泛型类类型实参，以及调用处显式类型实参。

当前不支持构造器重载、泛型方法重载、静态字段初始化表达式和静态字段继承；数组暂不参与 `Object` 继承，不支持数组字面量推断、数组复制和更高级集合。`throw`/`try`/`catch`、字符串拼接、`break`/`continue`、更完整的 native/标准库分层、程序参数/环境 API 和 JIT 也尚未实现。

`Object` 的默认语义：`equals` 按引用比较，`hashCode` 是稳定的 identity hash，`toString` 返回运行期类名；`getClass` 是 final，返回每个类唯一的 `Class` 单例。标量类型还不是 `Object`（当前没有装箱），`Class` 目前只暴露 `getName()`。

## KDK

KDK（Ketla Development Kit）的源码标准库位于 [kdk/](kdk/)。编译器会递归加载其中的 `.ketla` 文件，并给这些类型单元标记为 `Stdlib` 来源：

- KDK 文件必须位于 `kdk/ketla/...`，目录路径决定包名；不允许包含 `Main.ketla`；
- 用户项目仍然不能定义 `ketla.*`；只有 KDK 来源的类型可以使用这个保留包；
- KDK 根目录默认按以下顺序查找：`KETLA_KDK` 环境变量、可执行文件旁或安装根下的 `kdk/`、开发时的 `CARGO_MANIFEST_DIR/kdk`；
- 也可以在库 API 中调用 `compile_project_with_kdk` 显式指定 KDK 根目录；
- KDK 必须提供 `ketla.lang.Object` 和 `ketla.lang.Class` 根类型；它们也可以被用户代码自动引用，不需要显式 import；
- KDK 类可以用 `native` 方法声明把方法映射到编译器运行时；当前支持 `Object.getClass`、`Object.hashCode`、`Object.equals`、`OutputPrintStream.instance`、`OutputPrintStream.println`、`ErrputPrintStream.instance`、`ErrputPrintStream.println`。

## 编辑器支持

JetBrains IDE（RustRover、IntelliJ IDEA 等）的 TextMate bundle 位于 [editors/jetbrains/](editors/jetbrains/)，包含 `.ketla` 语法高亮、注释/折叠配置和常用代码片段，安装方式见 [editors/jetbrains/README.md](editors/jetbrains/README.md)。

## 测试

```sh
cargo test
```

## 设计

完整设计与已定决策见 [DESIGN.md](DESIGN.md)。
