# KDK（Ketla Development Kit）

这个目录是 KDK 的源码标准库根目录。编译器会递归加载其中的 `.ketla` 文件，并把它们作为 `Stdlib` 类型单元加入程序。

## 目录规则

- 所有 KDK `.ketla` 文件必须位于 `kdk/ketla/...` 下，目录路径就是包名。例如：

  ```text
  kdk/ketla/std/lang/Math.ketla   -> ketla.std.lang.Math
  ```

- KDK 不能包含 `Main.ketla`，也不需要入口块。
- KDK 可以定义 `ketla.*` 类型；用户项目仍然不能定义 `ketla.*`。
- KDK 必须提供根类型 `ketla.lang.Object` 和 `ketla.lang.Class`；所有用户类都隐式继承 `Object`。自定义 KDK 如果缺少它们，编译进入类型检查时会报错。
- 除 `Object`/`Class` 的隐式继承、`Class` 单例和 native 方法映射外，KDK 类型走普通 Ketla 类/接口流程。
- KDK 类可以用 `native` 方法声明把方法映射到编译器运行时；native 方法没有 body，由 `src/native.rs` 的注册表提供实现。

## 当前内容

- `ketla/lang/Object.ketla`：`ketla.lang.Object`，抽象对象根类型，提供 `toString`、`equals`、`hashCode` 和 `getClass`。
- `ketla/lang/Class.ketla`：`ketla.lang.Class`，运行期类型对象；构造器私有，每个类由编译器生成唯一的 `Class` 单例。
- `ketla/std/lang/Math.ketla`：`ketla.std.lang.Math`，提供 `int` 版本的 `absolute`、`min`、`max`。
- `ketla/std/sys/io/PrintStream.ketla`：`ketla.std.sys.io.PrintStream` 接口，声明泛型 `println`。
- `ketla/std/sys/io/OutputPrintStream.ketla`：实现 `PrintStream`，提供 native 的 `instance` 和写入标准输出的泛型 `println`。
- `ketla/std/sys/io/ErrputPrintStream.ketla`：实现 `PrintStream`，提供 native 的 `instance` 和写入标准错误的泛型 `println`。

## 加载方式

编译器默认按以下顺序查找 KDK 根目录：

1. `KETLA_KDK` 环境变量；
2. 可执行文件旁或安装根下的 `kdk/`；
3. 开发时的 `CARGO_MANIFEST_DIR/kdk`。

库 API 可以用 `compile_project_with_kdk` 显式指定 KDK 根目录：

```rust
compile_project_with_kdk(project_dir, output, Some(kdk_dir))?;
```

当前是 eager 加载：KDK 下所有 `.ketla` 文件都会进入编译。
