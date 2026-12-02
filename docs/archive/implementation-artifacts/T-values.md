# Mora  —  (T-Values)

> ****T-Num/T-Str/Bool/None/List/Dict/Closure  
> **Property tests**`tests/semantics_tests/values_test.rs`  `test_value_*`  
> ****`src/value.rs` (Value enum), `src/typeck/mod.rs` (type_of)

---

## 1. 

Mora ** + **

****
```
Types τ ::= Num          //  f64v0.53+  Int/Float
          | Str          // UTF-8
          | Bool         // 
          | None         //  Python's None
          | List<τ>      // 
          | Dict{Str: τ} // 
          | Closure      // λ(x).body
          | TraitObj     //  trait 
```

****
- v0.38  `Number` Int/Floatv0.53+  `Num(f64)`
- List ****
- Dict key  `Str`value 

---

## 2. 

###  T-NUM

****`n ∈ ℝ`

****
```
 (T-Num)
⊢ n : Num    n 
```

****
```
⊢ 42 : Num
⊢ 3.14 : Num
⊢ -1e10 : Num
```

****
```
42, σ ⇒ Value::Num(42.0)
3.14, σ ⇒ Value::Num(3.14)
```

---

###  T-STR

****`s`  UTF-8 

****
```
 (T-Str)
⊢ "s" : Str    s 
```

****
```
⊢ "hello" : Str
⊢ "" : Str
⊢ "" : Str      // 
```

****
```
"hello", σ ⇒ Value::Str("hello".to_string())
```

---

###  T-BOOL

****`b ∈ {true, false}`

****
```
 (T-True)
⊢ true : Bool

 (T-False)
⊢ false : Bool
```

****
```
⊢ true : Bool
⊢ false : Bool
```

---

###  T-NONE

****
```
 (T-None)
⊢ null : None    //  nil
```

****
```
⊢ null : None
```

---

###  T-LIST

****
1. `τ` 
2. `e₁, ..., eₙ`  `Γ ⊢ eᵢ : τ`

****
```
Γ ⊢ e₁ : τ   Γ ⊢ e₂ : τ   ...   Γ ⊢ eₙ : τ
 (T-List)
Γ ⊢ [e₁, e₂, ..., eₙ] : List<τ>
```

****
```
Γ ⊢ [] : List<τ>    
```

****
```
⊢ [1, 2, 3] : List<Num>
⊢ ["a", "b"] : List<Str>
⊢ [true, false] : List<Bool>
⊢ [] : List<α>      α 
```

****
```
[1, 2], σ ⇒ Value::List(vec![Num(1.0), Num(2.0)])
```

---

###  T-DICT

****
1.  `(kᵢ, vᵢ)``kᵢ` 
2. `Γ ⊢ vᵢ : τᵢ`values 

****
```
Γ ⊢ v₁ : τ₁   Γ ⊢ v₂ : τ₂   ...   Γ ⊢ vₙ : τₙ
 (T-Dict)
Γ ⊢ {"k₁": v₁, "k₂": v₂, ..., "kₙ": vₙ} : Dict{k₁:τ₁, k₂:τ₂, ..., kₙ:τₙ}
```

****
```
⊢ {"name": "Alice", "age": 30} : Dict{name:Str, age:Num}
⊢ {} : Dict{}                    // 
⊢ {"x": [1,2]} : Dict{x:List<Num>}
```

---

###  T-CLOSURE

****
1. `x` 
2. `τ_x` 
3. `body`  `Γ, x:τ_x`  `τ_body`

****
```
Γ, x:τ_x ⊢ body : τ_body
 (T-Closure)
Γ ⊢ λ(x:τ_x).body : τ_x → τ_body    
```

****
```
Γ, x:α ⊢ body : β
 (T-Closure-Poly)
Γ ⊢ λ(x).body : ∀α. α → β    
```

****
```
⊢ λ(x:int).x + 1 : int → int
⊢ λ(x).x : ∀α. α → α       // 
⊢ λ(y).[y, y*2] : ∀α. α → List<α>
```

---

###  T-TRAIT-OBJTrait 

****
1. `T`  trait
2. `S`  trait `T``S: T`
3. `e : S`e  S

****
```
S: T    Γ ⊢ e : S
 (T-TraitObj)
Γ ⊢ e as dyn T : dyn T
```

****
```
trait Display { fn show(self) -> Str }
struct User { name: Str }
impl Display for User { ... }

⊢ User{"Alice"} as dyn Display : dyn Display
```

---

## 3. Subtyping

Mora ********

###  SUB-LIST-COVARIANCE

****`S <: T`S  T 

****
```
S <: T
 (SUB-List)
List<S> <: List<T>
```

****
```
Int <: Num     //  Int 
⇒ List<Int> <: List<Num>
```

****v0.53+  Int/Float → Num

---

## 4. Property Tests

| Property |  |  |
|----------|------|---------|
| `P-TYPE-SAFE` |  | `test_type_safety()` |
| `P-T-NUM-EVAL` | `n, σ ⇒ Value::Num(n)` | `test_num_literal()` |
| `P-T-STR-EVAL` | `"s", σ ⇒ Value::Str(s)` | `test_str_literal()` |
| `P-T-LIST-HOMO` |  | `test_list_homogeneity()` |
| `P-T-DICT-KEY` | Dict key  | `test_dict_string_keys()` |
| `P-T-CLOSURE-TYPE` | `λ(x).body`  `τ_x → τ_body` | `test_closure_type()` |
| `P-T-EQUALITY` | `v₁ == v₂ ⇔ type(v₁)==type(v₂) ∧ value(v₁)==value(v₂)` | `test_value_equality()` |

---

## 5. 

### 

 `tests/semantics_tests/values_test.rs`

```rust
#[test]
fn test_num_literal() {
    // ⊢ 42 : Num
    run_type_check("42", "Num").unwrap();
    run_type_check("-3.14", "Num").unwrap();
}

#[test]
fn test_list_homogeneity() {
    // [1, "2"] should fail
    assert!(run_type_check("[1, \"2\"]", "_").is_err());
    
    // [1, 2] should pass
    run_type_check("[1, 2]", "List<Num>").unwrap();
}

#[test]
fn test_closure_type() {
    // λ(x:int).x + 1 : int → int
    run_type_check("λ(x:int).x + 1", "int → int").unwrap();
}
```

### Proptest 

```rust
proptest! {
    #[test]
    fn all_values_have_type(v in any_value()) {
        // 
        let ty = type_of(&v);
        prop_assert!(!ty.is_error());
    }
    
    #[test]
    fn list_elements_same_type(list in any_list()) {
        if let Value::List elems = list {
            if !elems.is_empty() {
                let first_ty = type_of(&elems[0]);
                for elem in &elems {
                    prop_assert_eq!(type_of(elem), first_ty);
                }
            }
        }
    }
}
```

---

## 6.  Rust 

| Mora  | Rust  |  |
|-----------|----------|------|
| `Num` | `f64` | v0.53+  Int/Float |
| `Str` | `String` / `&str` | UTF-8  |
| `List<τ>` | `Vec<τ>` |  |
| `Dict{k:τ}` | `HashMap<String, τ>` |  |
| `τ₁ → τ₂` | `fn(τ₁) -> τ₂` |  |

****
- Mora  Rust  `i32`, `u64`  `Num`
- Mora  List Rust  Vec 
- Mora ADT trait 

---

## 7. 

1. **TAPL** - Pierce, B. C. (2002). *Types and Programming Languages*. MIT Press.
   - Section 11.2: Values and Types
   - Chapter 12: Lists and Records

2. **SICP** - Abelson, H., & Sussman, G. J. (1996). *Structure and Interpretation of Computer Programs*.
   - Chapter 4: Metalinguistic Abstraction (for closure typing)

3. **HM ** - Milner, R. (1978). "A Theory of Type Inference". Journal of Logic Programming.

---

## 8. 

- **v0.37**:  `Num` vs `Number`  Int/Float 
- **v0.38**:  `Number` → `Num` `f64`
- **v0.50**:  `dyn` trait 
- **v0.53**:  + property test

---

##  A

****`λ(x:int).[x, x+1, x*2]`

****
```
1. λ(x:int).body where body = [x, x+1, x*2]
2. Context: x: int
3. x : int                     (by context)
4. x+1 : int                   (+ requires both args to be int)
5. x*2 : int                   (* requires both args to be int)
6. [x, x+1, x*2] : List<int>  (homogeneity satisfied)
7. Final: λ(x:int).[x, x+1, x*2] : int → List<int>
```

---

##  B

** 1: **
```mora
[1, "two", true]  //  Error: List elements must have same type
```

** 2: **
```mora
{1: "one", 2: "two"}  //  Error: Dict keys must be strings
```

** 3: **
```mora
let id = λ(x:int).x;
id("hello")  //  Error: expected int, got str
```

---

*2026-Q2 (Phase β)*