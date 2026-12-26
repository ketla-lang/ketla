# Ketla 语言 · v0.1 设计

> 状态：v0.1 设计定稿。M0（Main 入口、AOT 编译、基础类型与控制流）和 M1（普通类、字段、方法、`new`/`init`、`cuin`/`me`、用户类 import）均已实现；M2 的继承、抽象类、`svi`、虚分派、接口、泛型类/接口、方法级泛型、接口泛型方法、`Object` 根类型、`Class` 单例、方法重载、静态字段和数组类型也已实现。泛型构造器的部分推断形式、构造器重载和静态字段初始化等仍在进行中。

## 1. 定位

Ketla 是一门静态类型、面向对象、AOT 编译的命令式语言。语法有 Java 的骨架，成员和修饰符使用短词（`pub`、`svi`、`prt`、`stic`、`inst`、`fd`、`fn`、`gen`、`me`、`cuin`）。目标是让最小程序也保持显式、可读，并且能直接产出原生可执行文件。

关键取舍：

- 静态类型 + 局部类型推断：`var i = 0` 推断为 `int`，`var x = 0D` 推断为 `double`。
- 一个文件定义一个类或接口；Main 是特殊入口文件，不是普通类。
- 构造器通过特殊名称方法 `new` 和编译器参数 `init (me result)` 实现。
- 静态成员只通过类名访问，实例成员只通过实例访问；成员访问全部显式。
- 不使用 `this`；当前实例关键字是 `cuin`（CurrentInstance），只在 `inst` 方法中可用。
- AOT 优先。v0.1 的实现策略是直接生成 x86-64 Linux 静态 ELF 可执行文件；运行时通过系统调用访问内核，不依赖 `cc`、`ld` 或 libc。

## 2. 源文件、项目与包

- 源文件扩展名：`.ketla`。
- 项目：一个源目录；没有 manifest。递归扫描目录下所有 `.ketla` 文件。
- 一个文件定义一个类，类名是文件名去掉 `.ketla`，例如 `Sample.ketla` 定义类 `Sample`。
- 普通类文件结构：

  ```ketla
  import ...

  class {
      // 字段和方法
  }
  ```

- 目录路径决定包名：`app/util/Logger.ketla` 的类是 `app.util.Logger`，根目录下的文件属于默认包。
- 没有 `package` 声明。顶层包名 `ketla` 保留给标准库，用户项目不能定义以 `ketla` 开头的包。
- KDK 源码使用独立的 `kdk/` 根目录，按同样的目录/包规则加载；KDK 类型单元带 `Stdlib` 来源标记，只有它们可以定义 `ketla.*` 类型。KDK 不允许包含 `Main`。
- `import` 写在 `class` 块或 Main 块上方，导入完整类名：`import a.b.C`。同包类不需要导入。
- 一个普通类文件必须恰好有一个 `class` 块；一个 Main 文件不能有 `class` 块。
- 整个项目无论分布在哪些包中，都必须恰好有一个名为 `Main` 的文件（类 `Main`）：
  - 0 个：报找不到 Main；
  - 多个：报错并列出所有候选，例如 `Main`、`app.Main`；
  - 唯一存在但没有 `main` 块：报错；
  - 普通类出现 `main` 块：报错。
- Main 文件没有类名，不能被 `import`；但它的目录同样参与包解析，因此 Main 可以引用同包类。

## 3. Main 与入口块

Main 不是普通类，文件里只有 import 和入口块，没有字段/方法：

```ketla
import ketla.std.sys.io.OutputPrintStream

byte main {
    OutputPrintStream.instance().println("Hello World")
    return 0
}
```

`examples/classes/`（`Main.ketla` 与 `Sample.ketla`）演示普通类、字段、构造器、实例/静态方法、`cuin`/`me` 和同包类调用，输出：

```
5
10000
6
7
```

- 入口块固定写作 `byte main { ... }`，不是方法，没有参数，不能调用。
- 每个 Main 文件必须恰好有一个 `main` 块。
- `byte` 是有符号 8 位；`main` 必须返回 `byte`，进程退出码取低 8 位（例如 `-1` 在 Unix 上表现为 255）。
- 运行时栈帧显示为 `Class Main`。
- 程序参数和环境变量以后从标准库取得；`main` 块不接收参数。

## 4. 类型系统

### 4.1 类型

所有整数类型都是有符号的：

| 类型 | 位宽 | 范围 |
|---|---|---|
| `byte` | 8 | -128..127 |
| `short` | 16 | -32768..32767 |
| `int` | 32 | -2147483648..2147483647 |
| `long` | 64 | -9223372036854775808..9223372036854775807 |
| `float` | 32 位 IEEE 754 | — |
| `double` | 64 位 IEEE 754 | — |
| `bool` | — | `true` / `false` |
| `str` | — | 不可变字符串 |
| `void` | — | 只作为无返回值方法的返回类型 |

类类型由类名表示，例如 `OutputPrintStream`。所有类都隐式继承 `ketla.lang.Object`；接口引用也可以上转为 `Object`，因为运行期值总是某个类的实例。标量类型目前不是对象，也没有装箱。

数组类型写作 `[T]`，例如 `[int]`、`[str]`、`[[int]]`；数组值有运行期长度，元素按下标读写。数组目前不是 `Object` 子类型，也不能隐式转换为 `Object`。

`Object` 是抽象根类型，提供四个公开实例方法：

| 方法 | 默认语义 |
|---|---|
| `str toString()` | 返回运行期类名 |
| `bool equals(Object other)` | 按引用相等 |
| `int hashCode()` | 稳定的 identity hash（由对象地址派生） |
| `Class getClass()` | 返回运行期 `Class` 单例；该方法为 final |

每个类有唯一的 `ketla.lang.Class` 实例，由编译器生成并作为静态数据存放；`Class` 当前只提供 `getName()`。

### 4.2 字面量

整数字面量可以带类型后缀：

| 后缀 | 类型 |
|---|---|
| `B` | `byte` |
| `S` | `short` |
| `I` | `int` |
| `L` | `long` |
| `F` | `float` |
| `D` | `double` |

- 后缀区分大小写。`255B` 超过有符号 `byte` 的范围，是编译错误；`-128B` 合法。
- 后缀固定字面量类型，值必须在类型范围内。
- 不带后缀的整数按目标类型确定：有明确数值目标时按目标类型处理（整型做范围检查）；没有目标时默认 `int`。`byte main` 中的 `return 0` 合法。
- 带小数点或指数的字面量默认 `double`；`F` 表示 `float`，`D` 表示 `double`。`10D`、`20F` 这种没有小数点但带后缀的写法也合法。
- 布尔字面量 `true`/`false`；字符串字面量使用双引号。

### 4.3 数值转换

- `byte`、`short` 参与算术/比较时先提升到 `int`。
- 混合数值运算取 `double > float > long > int` 中较宽的类型（Java 风格）。
- 赋值、传参、返回值允许拓宽转换；收窄转换需要显式转换语法，v0.1 尚未提供。
- 整数除法向零截断；除以零是运行时错误。整数溢出采用二进制回绕。
- 字段没有默认值；所有实例字段必须由构造器 `new` 在所有路径上初始化。

## 5. 语句与语法

- 注释：`//` 和 `/* ... */`。
- 语句结束：换行或 `;`，分号可省略。括号 `(...)` 内的换行不结束语句。
- 行尾运算符可续行；链式调用可用下一行开头的 `.` 续行。
- 块用 `{}`，控制流语句必须带块。
- 控制流：

  ```ketla
  if (cond) { ... } else { ... }
  while (cond) { ... }
  for (cond, step) { ... }
  ```

- `for` 没有初始化段；初始化写在循环外。每轮先检查 `cond`，执行循环体，再执行 `step`。
- 条件必须是 `bool`，不做 Truthy 转换。
- 局部变量：

  ```ketla
  var i = 0
  int j = 1
  ```

  `var` 只能用于局部变量；字段、参数和返回值必须显式写类型。局部变量默认可变。
- 不引入 `null`；引用类型的值始终是有效对象。
- 非 `void` 方法（包括 `main`）必须在所有路径上返回。
- `break`/`continue` 暂未实现。

## 6. 普通类、成员、构造器、继承与接口（M1/M2）

### 6.1 声明

```ketla
// Sample.ketla
class {
    prt fd inst int field

    pub stic me fn new(int i) init (me result) {
        result.field = i
        return result
    }

    pub inst int fn get() {
        return cuin.field
    }

    pub stic Sample fn make(int i) {
        return Sample.new(i)
    }
}
```

实际的成员声明语法：

- 字段：`[pub|svi|prt] fd [inst|stic] <type> <name>`
- 方法：`[pub|svi|prt] [inst|stic] [native] [gen<...>] <return-type> fn <name>(<params>) { ... }`；`native` 方法省略 body
- 构造器：`[pub|svi|prt] stic me fn new(<params>) init (me result) { ... }`

字段可以是实例字段或静态字段。静态字段通过类名读写，按类存储，默认零初始化；目前不支持静态字段初始化表达式，也不支持静态字段继承。字段名不能与继承链中的字段隐藏，也不能与同类或继承来的方法/静态成员重名。只有实例字段占用对象布局；仅有静态字段的类不需要声明构造器。

实例方法、静态方法和接口方法支持按参数类型重载：同名方法只要参数列表不同就可以共存，返回类型不参与重载区分。重复参数列表（即使返回类型不同）会报错。静态方法与实例方法目前不能同名（即使参数不同）；静态方法也不能覆盖或隐藏继承成员。泛型方法不参与重载，构造器暂不支持重载。子类可以用完全相同的参数和返回类型覆盖父类的实例方法；同名的不同参数列表则是新增重载。方法必须有 `inst` 或 `stic` 限定，字段必须是 `inst` 或 `stic`。

`native` 方法没有 body，不能是构造器；它的实现由编译器 native 注册表提供。当前注册表包含 KDK 中的 `Object`、`OutputPrintStream` 和 `ErrputPrintStream` 的 native 方法；声明了注册表中不存在的 native 方法会在类型检查时报错。native 方法仍然遵守普通可见性规则。

`me` 是当前类类型的语法糖，等价于类名（如 `Sample`）。`cuin` 的类型是 `me`，只在 `inst` 方法中可用。构造器是 `stic` 的，因此构造器内不能使用 `cuin`。

### 6.2 访问规则

- 成员访问一律显式带接收者：
  - `inst` 方法中访问自己的成员：`cuin.field`、`cuin.method()`；
  - 静态成员：`Sample.staticMethod()`；
  - 构造器调用：`Sample.new(...)`；
  - `new` 方法内部：使用编译器通过 `init` 传入的实例参数（默认名字 `result`，名字可自定义）。
- 局部变量、参数直接写名字。
- 静态成员只允许通过类名访问，实例成员只允许通过实例访问。`inst.new(...)` 非法。
- 可见性：`pub` 公开，`svi` 仅当前类和子类可访问，`prt` 私有；私有成员只能在所在类内部访问。
- 实例方法默认虚分派；子类可以覆盖父类实例方法。静态方法不继承、不参与虚分派，只能通过声明它的类名访问。
- 子类可以用 `super.method(...)` 直接调用父类实现；构造器内只允许 `super.new(...)`。
- 不使用 `this`；当前实例写作 `cuin`。

### 6.3 构造器

- 构造器是一个特殊名称的方法 `new`，调用形式为 `Sample.new(1)`。
- 构造器目前不支持重载；每个类最多声明一个 `new`。
- 构造器必须声明为 `stic`，返回类型必须是当前类（`me` 或类名），并且必须恰好有一个 `init` 参数，其类型必须是当前类。
- `init (...)` 声明编译器注入的额外参数；目前只有 `new` 使用它，且只注入一个 `me` 实例。参数名可自定义，不要求叫 `result`。
- 编译器负责分配新实例，把它作为 `init` 参数传入；`new` 内必须通过该参数初始化字段，并返回它。
- `new` 必须在所有返回路径上给每个实例字段赋值，否则编译错误。
- `init` 参数在构造器内只能出现在两个位置：作为直接字段赋值的目标（`result.field = expr`，且必须是简单赋值），或作为 `return result` 的返回值。读取字段、把参数传给方法、赋给其他变量、作为参数或使用复合赋值都会报错。
- 字段初始化检查按控制流分支求交集：`if` 两个分支都赋值才算赋值；循环体内赋值不保证循环结束后字段已初始化。
- 构造器不能返回除 `init` 参数以外的对象，也不能用局部变量遮蔽 `init` 参数名。
- 字段声明不支持初值语法；没有实例字段的类可以省略 `new`，由编译器提供隐式无参构造器。有字段但没有 `new` 的类报错。
- `new` 可以是私有方法，用于实现单例工厂。
- 构造器不被继承。子类显式声明 `new` 时，第一条语句必须是 `super.new(...)`；但隐式根类 `Object` 是例外，直接继承 `Object` 的类不需要写 `super.new()`。父类构造器必须是 `pub` 或 `svi` 可访问的。
- 子类没有 `new`、没有自己的字段，并且父类有可访问的无参构造器时，编译器生成隐式子类构造器并自动调用父类构造器；否则报错。
- 抽象类（`abs class`）不能被 `new`，但可以有构造器供子类调用。`super.new(...)` 只能在构造器中使用，`super.method(...)` 只能在实例方法中使用；`super` 不能作为值或用于字段访问。

### 6.4 继承、抽象类与接口（M2 已实现）

类头语法：

```ketla
abs class inherit Parent impl I1, I2 { ... }
class inherit Parent { ... }
```

- 单继承；父类必须是类，不能是接口。
- 所有类最终继承 KDK 的 `ketla.lang.Object`；`Object` 自身由 KDK 声明，继承链不能脱离这个根。
- `abs class` 不能直接实例化，可以包含字段、构造器、具体方法和无 body 的抽象方法。
- 抽象方法写成没有 body 的签名，例如 `pub inst int fn area();`。只有 `abs class` 可以声明抽象方法；抽象方法不能是 `stic` 或 `prt`。具体类必须实现所有继承来的抽象方法。
- `svi` 表示只有当前类及其子类可以访问。接口实现方法必须是 `pub`。
- 字段名不能在继承链中重复；子类不能通过同名字段隐藏父类字段。
- 子类声明同名实例方法时必须是合法覆盖：参数类型、返回类型必须完全一致，可见性不能收窄；父类 `prt` 方法不能被覆盖。
- 实例方法默认虚分派。静态方法不被继承、不参与虚分派，且不能与继承来的成员重名。

接口文件：

```ketla
// I.ketla
interface {
    int fn value()
}
```

- 接口名同样由文件名决定。
- 接口方法只写签名，不带 `pub`/`inst`，方法隐式是公开的实例抽象方法；接口方法也可以声明 `gen<...>` 方法级类型参数。
- 接口方法支持按参数类型重载；实现类必须为接口中的每个签名提供公开实现。
- 接口不能有字段、构造器、静态方法或默认方法；第一版暂不支持接口继承。
- 类可以同时实现多个接口：`class impl I1, I2 { ... }`；`implement` 是 `impl` 的等价写法。
- 父类实现的接口会被子类继承；接口方法可以由继承来的公开具体方法实现。
- 抽象类可以实现接口而暂不实现全部方法；具体类必须实现全部接口方法。
- 接口类型可以用于字段、参数、局部变量和返回值；类实例可以隐式拓宽为父类或已实现接口类型，不能反向收窄。
- 接口引用可以上转为 `Object`；虽然接口不显式继承 `Object`，但运行期对象都继承 `Object`，因此接口值也可以调用 `toString`、`equals`、`hashCode` 和 `getClass`，并仍按运行期实际类虚分派。
- 泛型类、泛型接口、接口泛型方法和类级类型参数见 6.5/6.6；数组见 6.7。构造器重载和泛型方法重载在后续阶段实现。

### 6.5 方法级泛型（M2 已实现部分）

方法可以在返回类型前声明类型参数：

```ketla
pub stic gen<T> T fn id(T x) {
    return x
}
```

- `gen<T>` 声明方法自己的类型参数；类型参数只在该方法签名和 body 内有效，与类级类型参数无关。
- 类型参数可以用于参数类型、返回类型和局部变量类型。
- 当前类型参数是无界的：可以赋值、传参、返回、存储，但不能直接做算术、比较、字段访问、方法调用或 `println`；`T.class` 尚未实现。
- 泛型方法必须有 body，不能是构造器，也不能被覆盖或重载；接口泛型方法只写签名，由实现类提供具有相同签名的泛型方法。实例泛型方法不进入普通方法 vtable；通过接口调用泛型方法时，后端按运行时对象的 vtable 识别具体实现类，再调用对应的单态化实例。
- 泛型方法当前也不能与方法重载混用：一个名字一旦声明为泛型方法，就不能再声明同名的其他方法。
- 调用时从实参推断类型参数。无后缀整数字面量会推断为 `int`，或按已绑定的数值类型做范围转换；如果某个类型参数无法从实参推断，会报错，尚不支持从期望返回类型或显式类型实参推断。
- 多个实参对同一类型参数产生不一致的具体类型时，调用报错。
- 类型参数名遮蔽同名类/接口名。
- 后端按具体类型实参单态化：每个应用组合生成一个独立的机器码函数，类型实参参与代码标签编码。
- 静态泛型方法不继承；实例泛型方法可以被子类直接调用，但不参与虚分派，也不能在子类中重新声明。
- 泛型方法 body 可以调用其他泛型方法，包括递归调用；代码生成会遍历实例化出的方法 body，继续收集和生成新的单态化实例。
- 泛型类、泛型接口和类级类型参数见 6.6。

### 6.6 泛型类与泛型接口（M2 已实现）

类和接口可以在头部声明类型参数，并在类型位置使用类型实参：

```ketla
// Box.ketla
class gen<T> impl I<T> {
    prt fd inst T value

    pub stic me fn new(T value) init (me result) {
        result.value = value
        return result
    }

    pub inst T fn get() {
        return cuin.value
    }
}

// 使用
Box<int> b = Box.new(5)
```

```ketla
// I.ketla
interface gen<T> {
    T fn get()
}
```

- 类级类型参数作用于字段、构造器、方法签名、方法 body 和父类/接口类型；接口类型参数作用于接口方法签名。
- 类型实参可以是基本类型、类、接口、数组或另一个泛型实例；嵌套如 `Box<Box<int>>`、`Box<I<int>>`、`Box<[int]>` 合法。`void` 不能作为类型实参。
- 类型实参数量和泛型参数数量必须一致；不能把泛型模板当作裸类型使用。
- 类/接口级类型参数在方法级 `gen<U>` 中被同名 `U` 遮蔽；方法级类型参数优先。
- 泛型类支持字段、构造器、普通方法、方法级泛型、继承、抽象方法、接口实现和接口类型字段/参数/返回值。
- 泛型接口可以被泛型类或非泛型类以具体类型实参实现；支持 `class inherit Base<T>`、`class impl I<int>` 等泛型继承/接口组合。
- 在类型检查前，泛型模板会按具体类型实参展开成具体类型：每个 `(模板, 类型实参)` 组合有独立的内部类型、方法槽、vtable 和单态化函数。类型实参编码进内部类名和代码标签。
- 泛型构造器当前从**期望类型**推断类级类型实参：支持 `Box<int> b = Box.new(0)`、对已有变量赋值和 `return Box.new(...)` 等上下文。尚不支持只从构造器实参推断（如 `var b = Box.new(0)`）、从父类/接口期望类型反推，以及把构造器调用直接放在方法参数等无期望类型的上下文中。
- 泛型类上的静态方法调用目前没有类类型实参推断方式，尚不支持；泛型方法仍仅接受方法级类型实参，不能在方法级类型参数上再实例化泛型类（例如 `Box<U>`）。
- 泛型模板在实例化时展开并进入普通类型检查；未被实例化的泛型模板不会做完整 body 类型检查，且暂不支持 `T.class`、类型上界和调用处显式类型实参。

### 6.7 数组类型

数组类型写作 `[T]`，`T` 可以是标量、类、接口、另一个数组或泛型类型；数组值本身有运行期长度。

```ketla
[int] a = [int, 5]:[1, 2, 3, 4, 5]
[int] b = [int, 5]:(index -> {
    return index * 2
})

int x = a[0]
a[1] = 9
int n = a.length
```

- 类型部分只写 `[T]`，不写长度；长度属于数组值。
- 创建形式一：`[T, LEN]:[e1, e2, ...]`。`LEN` 必须是常量整数，且必须等于元素数量；元素类型必须可赋值给 `T`。
- 创建形式二：`[T, LEN]:(index -> { ... return value })`。`LEN` 是整数表达式，`index` 是 `int` 参数，填充体必须在所有路径上返回 `T`；填充体可以引用外层局部变量和当前类成员。
- `arr[index]` 读写元素，索引必须是整数类型；越界或负索引会产生运行时错误。`arr.length` 是只读 `int`。
- 数组支持作为字段、参数、返回值和泛型类型实参，也支持嵌套数组；目前数组不是 `Object` 子类型，不能上转为 `Object`，也没有集合类或数组复制 API。
- 数组对象由 arena 分配，布局为“长度 + 元素”，不进行垃圾回收。

## 7. 表达式与方法调用

- 算术：`+ - * / %`；比较：`== != < <= > >=`；逻辑：`&& || !`；赋值：`=` 及 `+= -= *= /= %=`。
- `==`/`!=` 支持数值、`bool` 和 `str`（字符串按内容比较）；其他类型相等性不在 v0.1。
- 方法调用链：`OutputPrintStream.instance().println(i)`。
- `PrintStream.println<T>` 的类型参数可以是标量或类/接口；类/接口值会先虚调用 `toString()`，再按字符串打印。
- 工厂/构造器/静态方法名与方法调用严格分离：静态通过类名，实例通过实例。
- 重载解析先按实参数量筛选，再按实参类型到参数类型的可赋值性筛选；多个候选都可行时选择参数类型最具体的那个，无法唯一确定时报歧义错误。无后缀整数字面量会按目标参数类型做范围检查，例如 `pick(1)` 优先匹配 `byte`，`pick(300)` 不匹配 `byte`。
- 实例方法重载在类内和继承链上解析；接口重载按接口方法签名分派；`super.method(...)` 同样执行重载解析。
- 数组下标写作 `arr[index]`，`.length` 读取运行期长度；下标和 `.length` 的语义见 6.7。
- `super.method(...)` 调用父类实现；`super.new(...)` 是构造器中的特殊语句，不是普通表达式。
- 实例方法调用按对象实际类型虚分派；接口值调用也走接口方法槽的虚分派。
- `Object` 的 `getClass` 是 final；`toString`、`equals`、`hashCode` 可被子类覆盖。
- 泛型方法调用从实参推断类型参数并直接调用对应的单态化函数；实例泛型方法不走普通方法 vtable，接口泛型方法通过运行时类型分派选择具体实现类的单态化函数。
- 泛型类构造器从期望类型推断类级类型实参，并展开为对应具体类型的构造器调用；没有期望类型时当前不会从实参单独推断类级类型实参。
- 字符串在 v0.1 支持字面量、打印和相等比较；拼接等在后续版本加入。

## 8. 标准库（KDK）

标准库由 KDK 源码类和 native 方法组成：KDK 类使用普通 Ketla 语法，需要直接调用运行时/系统能力的方法用 `native` 声明，由编译器映射到运行时。

### 8.1 KDK 加载

- KDK 根目录递归加载 `kdk/ketla/**/*.ketla`；目录路径决定包名，文件名决定类名。
- KDK 类型单元在 `Program` 中标记为 `Stdlib`；用户项目定义 `ketla.*` 仍然报错。
- KDK 不需要也不能包含 `Main.ketla`。
- KDK 必须提供根类型 `ketla.lang.Object` 和 `ketla.lang.Class`；用户类和接口都依赖这些根语义。
- 除 `Object`/`Class` 的根类型语义和 native 方法映射外，KDK 类型走普通的词法、语法、泛型展开、类型检查和代码生成流程，不使用其他 builtin 特判。
- KDK 根目录的查找顺序：`KETLA_KDK` 环境变量；可执行文件旁或安装根下的 `kdk/`；开发时的 `CARGO_MANIFEST_DIR/kdk`。库 API `compile_project_with_kdk` 可以显式传入根目录。
- 当前 KDK 是 eager 加载：KDK 下所有 `.ketla` 文件都会进入编译；后续可以按 import 可达性改为懒加载。

### 8.2 native 方法

- 方法声明可以在 `inst`/`stic` 后加 `native`：`[pub|svi|prt] [inst|stic] native [gen<...>] <return-type> fn <name>(<params>)`。native 方法没有 body，不能是构造器。
- native 方法由编译器侧的 native 注册表提供实现；注册表按 `(类完整名, 方法名)` 查表，当前支持三类映射：
  - `Runtime`：把现有参数直接尾调用到运行时函数；
  - `DataLabel`：无参静态方法返回一个运行时数据标签地址；
  - `Println(fd)`：泛型实例方法按具体类型实参选择 `ketla_println_*`，并把 `fd` 作为输出描述符传给运行时。
- 注册表位于 `src/native.rs`；KDK 声明了注册表中不存在的 native 方法会报编译错误。
- 非泛型 native 方法会生成一个 thunk：`Runtime` 直接跳转到运行时函数，`DataLabel` 返回数据标签地址；因此 native 实例方法也可以进入 vtable。
- 当前 native 注册表提供 `Object.getClass`、`Object.hashCode`、`Object.equals`，以及 `OutputPrintStream.println`（标准输出）和 `ErrputPrintStream.println`（标准错误）。`println` 的类型实参可以是标量或类/接口；类型参数无法在调用处解析时会被拒绝。
- native 方法仍受普通可见性规则约束。

### 8.3 当前标准库类

`ketla.lang.Object`（KDK 根类）：

```ketla
abs class {
    pub stic me fn new() init (me result) {
        return result
    }

    pub inst native Class fn getClass()
    pub inst native int fn hashCode()
    pub inst native bool fn equals(Object other)

    pub inst str fn toString() {
        return cuin.getClass().getName()
    }
}
```

- 所有类隐式继承它；直接继承 `Object` 的类不需要写 `super.new()`。
- `getClass` 是 final；默认 `toString` 返回运行期类名，默认 `equals` 按引用比较，默认 `hashCode` 是 identity hash。
- 当前没有装箱，标量不是 `Object`。

`ketla.lang.Class`（KDK 类型对象）：

```ketla
class {
    prt fd inst str name

    prt stic me fn new(str name) init (me result) {
        result.name = name
        return result
    }

    pub inst str fn getName() {
        return cuin.name
    }
}
```

- 每个类只有一个由编译器生成的 `Class` 单例；`getClass` 返回该单例。
- 构造器是私有的，用户不能创建新的 `Class` 对象；当前只提供 `getName()`。

`ketla.std.sys.io.PrintStream`（KDK 接口）：

```ketla
interface {
    gen<T> void fn println(T value)
}
```

- 抽象标准输出的 `println<T>` 行为。
- `OutputPrintStream` 和 `ErrputPrintStream` 都实现该接口；接口值可以在运行时指向这两种流，并按实际流选择标准输出或标准错误。

`ketla.std.sys.io.OutputPrintStream`（KDK 类）：

```ketla
import ketla.std.sys.io.PrintStream

class impl PrintStream {
    prt stic me fn new() init (me result) {
        return result
    }

    pub stic native me fn instance()
    pub inst native gen<T> void fn println(T value)
}
```

API：

```ketla
static OutputPrintStream instance()
void println(int | byte | short | long | float | double | bool | str)
```

- `instance()` 返回单例（运行时静态对象），通过类名调用。
- `println` 通过实例调用；标量类型按具体类型选择打印辅助函数，类/接口值先虚调用 `toString()` 再打印字符串。
- 打印格式：整数按十进制，`bool` 为 `true`/`false`，`str` 原样，浮点使用 `%g`。
- 该类不再是编译器 builtin 特判，而是 KDK native 类。

`ketla.std.sys.io.ErrputPrintStream`（KDK 类）：

```ketla
import ketla.std.sys.io.PrintStream

class impl PrintStream {
    prt stic me fn new() init (me result) {
        return result
    }

    pub stic native me fn instance()
    pub inst native gen<T> void fn println(T value)
}
```

- API 与 `OutputPrintStream` 相同，但 `println` 写入标准错误。
- `main` 直接 `return` 退出，不提供 `Sys.exit`；退出状态由入口块返回值决定。
- 获取程序参数/环境、文件系统、输入流等接口尚未实现。

## 9. 运行时错误与诊断

- 编译错误格式：

  ```
  error: <message>
    --> <file>:<line>:<column>
     |
  N  | <source line>
     |     ^
  ```

- 运行时错误会中止程序并以非零状态退出，例如：

  ```
  runtime error: division by zero
      at Class Sample.fail (Sample.ketla:8:18)
      at Class Main (Main.ketla)
  ```

- 最内层栈帧显示类/方法名、文件和 `行:列`；外层栈帧只显示类/方法名和文件。Main 的帧名为 `Class Main`，实例/静态方法的帧名为 `Class <类名>.<方法名>`，构造器的帧名为 `Class <类名>.new`。
- v0.1 只有运行时错误栈，没有 `throw`/`try`/`catch`。
- 整数除零、整数取余除零是运行时错误；浮点除零沿用 IEEE 754 语义。

## 10. 编译实现

- 单 crate Rust 项目，手写词法分析器和递归下降解析器，无外部 crate 依赖。
- 流水线：扫描用户项目并加载 KDK → 词法分析 → 语法分析 → 泛型展开 → 类型检查 → 原生 x86-64 代码生成 → 写出静态 ELF 可执行文件。
- 在普通类型检查前增加泛型展开阶段：按使用点把类/接口模板实例化为具体类型，替换相关类型名和构造器调用，移除模板定义并补齐实例化类型的 import。之后普通类型检查和原生后端只处理具体类型。
- 原生后端由手写的 x86-64 指令编码器和 ELF64 写出器组成，不调用汇编器、链接器或 C 编译器；目标固定为 x86-64 Linux。
- 所有值在调用约定中都占一个 64 位字；整数按类型符号扩展，浮点值把位模式放在低位。调用者按源码顺序把参数压栈，被调用者从栈上读取参数，结果放在 `rax`。整数加减乘按 32/64 位自然回绕，除法/取模走带除零检查的运行时辅助函数。
- 每个对象以 vtable 指针开头，字段按父类在前、子类在后的顺序各占一个 8 字节槽；接口值就是对象指针。vtable 指针前的一个 8 字节字指向该类的 `Class` 元数据对象，`getClass` 通过 `vtable - 8` 取得这个单例。
- 实例方法、静态方法和构造器主体直接生成为机器码函数，标签中编码类名、方法名和参数类型签名；这样同名重载拥有不同函数标签。实例方法的第一个参数是接收者；每个类生成虚表，重载方法各占一个槽，调用点从对象的 vtable 中取目标函数并直接调用。`super.method(...)` 和 `super.new(...)` 直接调用父类实现或父类构造器主体。
- 静态字段生成独立的静态数据标签，不在对象布局内；默认值为 0，通过类名取地址读写。
- 数组布局为 8 字节长度加若干 8 字节元素。`ketla_array_new` 负责检查负长度、分配内存并写入长度；`ketla_array_at` 负责下标越界检查并返回元素地址。填充体在创建点内联展开为循环，`return` 被编译为写入当前元素并跳到循环递增。
- 泛型方法不生成模板机器码，而是按调用处推断出的具体类型实参单态化：代码生成遍历可达调用链，为每个 `(声明类, 方法名, 类型实参)` 组合生成独立函数，类型实参编码进标签；递归调用和新发现的调用会继续加入实例化队列。
- KDK 的 native 方法没有 body；类型检查阶段验证 `(类完整名, 方法名)` 在 `src/native.rs` 的注册表中存在实现。非泛型 native 方法生成 thunk：`Runtime` 映射直接尾调用运行时函数，`DataLabel` 映射返回静态数据地址；泛型 native `println` 在调用点按具体类型实参选择 `ketla_println_*`、传入输出描述符，或对类/接口值虚调用 `toString` 后打印。接口泛型方法调用按运行时 vtable 选择实现类，再调用对应的单态化函数或 native 打印辅助函数。
- 每个类生成构造器主体；具体类生成分配对象、写入 vtable 并调用构造器主体的 wrapper；抽象类不生成 wrapper。子类构造器中的 `super.new(...)` 直接调用父类构造器主体，`super.method(...)` 直接调用父类实现。
- 运行时（写入/退出/`mmap` 系统调用、运行时错误栈、打印、整数除法检查、对象 identity hash/identity equals、数组长度/越界检查、输出流单例、bump arena 分配和调用帧栈）也是由同一组编码器生成的机器码，不链接 libc。对象由 arena 分配并清零；程序退出时不回收。每个类的 `Class` 单例和类名字符串是静态数据。
- 当前后端是 AOT；未来 JIT 可复用前端和类型检查，替换原生后端。
- `run` 在系统临时目录写出唯一可执行文件，运行后清理；`build` 通过临时文件加 `rename` 原子地写出目标路径，并保留产物。

CLI：

```
ketla run [PROJECT_DIR]
ketla build [PROJECT_DIR] [-o OUTPUT]
ketla --help
ketla --version
```

`build` 未指定 `-o` 时，输出到当前目录，文件名为项目目录名。

## 11. 里程碑与当前状态

### M0（已实现）

- 项目扫描、唯一 Main 规则；
- Main 文件解析与 `byte main` 入口；
- `var`/显式局部类型、字面量与类型推断；
- 基础类型（含全部六种数值类型）、算术/比较/逻辑、赋值；
- `if`/`else`、`while`、`for (cond, step)`、`return`；
- 标准库 `PrintStream` 接口及 `OutputPrintStream` / `ErrputPrintStream`（当前由 KDK native 类提供）；
- x86-64 Linux 原生 ELF AOT 后端；
- 编译诊断和运行时错误栈。

已验证：`cargo test` 全部通过，其中包含 `examples/hello` 的 AOT 编译与运行测试。

M0 不含：普通类、字段、方法、`new`/`init`、用户包的 import；这些由 M1 实现。

### M1（已实现）

- 普通类 `class { ... }`；
- 字段、实例方法、静态方法、`pub`/`prt`、`cuin`/`me`；
- 构造器 `new` 与 `init` 编译器参数、字段初始化检查；
- 用户类 import、目录包解析和同包类型引用；
- 私有构造器与工厂方法、隐式零参构造器；
- 方法和构造器的运行时栈帧；
- 把所有 Main/普通类入口规则落实到普通类文件。

已验证：`cargo test` 全部通过，其中包含 `examples/hello` 与 `examples/classes` 的 AOT 编译与运行测试，以及构造器、可见性、import、静态/实例分离、运行时栈帧等方面的端到端测试。

M1 不含：静态字段、继承/接口/泛型、方法重载、数组/集合、`throw`/`try`/`catch`、字符串拼接、`break`/`continue`、程序参数/环境 API 和 JIT。

### M2（进行中：继承/接口/泛型/重载/静态字段/数组已实现）

已实现：

- 单继承、`abs class`、无 body 抽象方法、`svi` 可见性；
- `super.new(...)`、`super.method(...)`、父类构造器链和隐式子类构造器；
- 实例方法虚分派、覆盖校验、字段/静态成员冲突校验；
- 接口文件 `interface { ... }`、`impl`/`implement`、多接口实现、接口类型字段/参数/返回值；
- 继承与接口组合（抽象类实现接口、继承实现接口、继承接口实现）；
- 对象头/vtable、接口分发、运行时栈帧中的继承构造器帧；
- 方法级泛型 `gen<T>`、实参类型推断、递归/嵌套调用发现和单态化生成；
- 接口泛型方法声明、实现签名校验和通过接口的动态分派；
- `ketla.lang.Object` 根类型（`toString` / `equals` / `hashCode` / final `getClass`）与 `Class` 单例；
- 实例方法/静态方法/接口方法按参数类型重载，支持继承链重载、`super` 重载解析和实参最具体匹配；
- 静态字段：按类存储、零初始化、类名访问；
- 数组类型 `[T]`：列表/填充创建、下标访问、只读 `.length`、越界和负长度运行时检查；
- 泛型类/接口 `class gen<T>`、`interface gen<T>`、类型实参、泛型继承/接口实现与方法级泛型组合；
- 泛型类字段/构造器/方法单态化，泛型构造器从期望类型推断类级类型实参；
- 继承、接口和泛型方法的端到端测试。

尚未实现：

- 泛型构造器从实参独立推断、泛型类静态方法调用、泛型方法参数作为泛型类类型实参、调用处显式类型实参、`T.class` 和类型上界；
- 构造器重载、泛型方法重载、静态字段初始化表达式和静态字段继承；
- 数组参与 `Object` 类型体系、数组复制/切片、动态集合、`Option`/lambda、完整的 native/标准库分层、异常、字符串拼接、`break`/`continue`。

已验证：`cargo test` 全部通过，覆盖 M0/M1、继承/抽象类/接口、泛型类/接口、泛型方法、接口泛型方法、`Object`/`Class`、方法重载、静态字段、数组和 KDK 输出流的端到端测试（当前 74 个）。

### KDK（进行中：stdlib loader 与基础 native 层已实现）

已实现：

- `kdk/` 源码树加载、`Stdlib` 来源标记，以及用户项目不能定义 `ketla.*` 的规则；
- `KETLA_KDK` 环境变量和 `compile_project_with_kdk` 对 KDK 根目录的覆盖；
- 首个 KDK 源码类 `ketla.std.lang.Math`；
- 必需的 KDK 根类型 `ketla.lang.Object` 和 `ketla.lang.Class`；每个类有唯一的 `Class` 单例；
- `native` 方法声明和编译器 native 注册表；
- `ketla.std.sys.io.PrintStream` 接口，以及实现它的 `OutputPrintStream`（标准输出）和 `ErrputPrintStream`（标准错误）；
- 标准输出/标准错误使用 native `instance` / `println`；
- 端到端测试覆盖 KDK 类 import、自定义 KDK 根目录、KDK 目录布局校验、接口分发、native 输出流和 `Object`/`Class`。

尚未实现：

- 更多 native 能力：文件、环境、程序参数、字符串/内存操作等；
- 更多 `ketla.std.*` 类，以及完整标准库 API；
- KDK 的懒加载、版本和 manifest 等。

## 12. 后续议题

- 泛型构造器从实参独立推断和从父类/接口期望类型反推；
- 泛型类静态方法调用、调用处显式类型实参、泛型方法参数作为泛型类类型实参、`T.class` 和类型上界；
- 从期望返回类型推断泛型方法的类型实参；
- 构造器重载、泛型方法重载、返回类型重载；
- `throw`/`try`/`catch` 与异常类；
- 数组与 `Object` 的关系、数组复制/切片、动态集合、字符串拼接与更多 `str` 操作；
- 静态字段初始化表达式与静态字段继承；
- 标量装箱、引用类型的 `==`/`!=` 语义，以及 `Object`/`Class` 的更多 API（如 `hashCode` 契约和更多类型信息）；
- 包级/继承可见性的进一步细化；
- 更完整的 native/Ketla 标准库分层、`MaybeUninit`/`Option`/动态容器；
- 程序参数、环境变量、输入输出等其他标准库类；
- JIT 后端；
- 二进制名与文件扩展名的最终命名。

## 13. 参考示例

`examples/hello/Main.ketla`：

```ketla
import ketla.std.sys.io.OutputPrintStream

byte main {
    OutputPrintStream.instance().println("Hello World")
    return 0
}
```
