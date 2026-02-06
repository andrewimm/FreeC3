pub mod api_engine;
pub mod api_tile;
pub mod api_unit;
pub mod api_unit_type;

use mlua::{Lua, Result as LuaResult};

/// The script engine wraps a sandboxed Lua 5.4 state.
///
/// Dangerous globals (`os`, `io`, `loadfile`, `dofile`) are removed during
/// construction.  The `load` function is replaced with a version that rejects
/// binary (bytecode) chunks.
pub struct ScriptEngine {
    pub lua: Lua,
}

impl ScriptEngine {
    /// Create a new sandboxed Lua state.
    pub fn new() -> LuaResult<Self> {
        let lua = Lua::new();

        // Remove dangerous standard library modules / globals.
        lua.load(
            r#"
            os       = nil
            io       = nil
            loadfile = nil
            dofile   = nil

            -- Replace `load` with a wrapper that rejects bytecode.
            local _raw_load = load
            load = function(chunk, chunkname, mode, env)
                if type(chunk) == "string" and chunk:sub(1,1) == "\x1b" then
                    error("bytecode loading is disabled")
                end
                -- Only allow text mode.
                return _raw_load(chunk, chunkname, "t", env)
            end
            "#,
        )
        .exec()?;

        // Load the hook system.
        lua.load(include_str!("hooks.lua"))
            .set_name("hooks.lua")
            .exec()?;

        Ok(Self { lua })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_script_engine_new_succeeds() {
        let engine = ScriptEngine::new().expect("ScriptEngine::new() should succeed");
        // Verify `os` is nil.
        let result: mlua::Value = engine
            .lua
            .load("return os")
            .eval()
            .expect("eval should work");
        assert!(result.is_nil(), "os should be nil");
    }

    #[test]
    fn test_sandbox_os_execute_blocked() {
        let engine = ScriptEngine::new().unwrap();
        let result = engine.lua.load(r#"os.execute("echo hi")"#).exec();
        assert!(result.is_err(), "os.execute should be blocked");
        let err_msg = result.unwrap_err().to_string();
        assert!(
            err_msg.contains("nil"),
            "error should mention nil: {err_msg}"
        );
    }

    #[test]
    fn test_sandbox_io_open_blocked() {
        let engine = ScriptEngine::new().unwrap();
        let result = engine.lua.load(r#"io.open("/etc/passwd")"#).exec();
        assert!(result.is_err(), "io.open should be blocked");
        let err_msg = result.unwrap_err().to_string();
        assert!(
            err_msg.contains("nil"),
            "error should mention nil: {err_msg}"
        );
    }

    #[test]
    fn test_sandbox_loadfile_blocked() {
        let engine = ScriptEngine::new().unwrap();
        let result = engine.lua.load(r#"loadfile("foo.lua")"#).exec();
        assert!(result.is_err(), "loadfile should be blocked");
    }

    #[test]
    fn test_sandbox_dofile_blocked() {
        let engine = ScriptEngine::new().unwrap();
        let result = engine.lua.load(r#"dofile("foo.lua")"#).exec();
        assert!(result.is_err(), "dofile should be blocked");
    }

    #[test]
    fn test_sandbox_load_bytecode_blocked() {
        let engine = ScriptEngine::new().unwrap();
        // \x1b is the Lua bytecode header byte
        let result = engine.lua.load(r#"load("\27Lua\0\0")"#).exec();
        assert!(result.is_err(), "bytecode load should be blocked");
    }

    #[test]
    fn test_sandbox_load_text_allowed() {
        let engine = ScriptEngine::new().unwrap();
        let result: i32 = engine
            .lua
            .load(r#"local f = load("return 42"); return f()"#)
            .eval()
            .expect("text load should work");
        assert_eq!(result, 42);
    }

    // ── Hook system tests ────────────────────────────────────────────

    #[test]
    fn test_hooks_globals_available() {
        let engine = ScriptEngine::new().unwrap();
        let has_register: bool = engine
            .lua
            .load("return type(register_hook) == 'function'")
            .eval()
            .unwrap();
        let has_fire: bool = engine
            .lua
            .load("return type(fire_hook) == 'function'")
            .eval()
            .unwrap();
        assert!(has_register, "register_hook should be a global function");
        assert!(has_fire, "fire_hook should be a global function");
    }

    #[test]
    fn test_hook_handler_receives_and_modifies_context() {
        let engine = ScriptEngine::new().unwrap();
        let result: i32 = engine
            .lua
            .load(
                r#"
                register_hook("test_event", function(ctx)
                    ctx.value = ctx.value + 1
                end)
                local result = fire_hook("test_event", { value = 10 })
                return result.value
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(result, 11);
    }

    #[test]
    fn test_hook_priority_ordering() {
        let engine = ScriptEngine::new().unwrap();
        let result: String = engine
            .lua
            .load(
                r#"
                register_hook("test_order", function(ctx)
                    ctx.order = ctx.order .. "B"
                end, 200)
                register_hook("test_order", function(ctx)
                    ctx.order = ctx.order .. "A"
                end, 50)
                register_hook("test_order", function(ctx)
                    ctx.order = ctx.order .. "C"
                end, 300)
                local result = fire_hook("test_order", { order = "" })
                return result.order
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(result, "ABC");
    }

    #[test]
    fn test_hook_cancellation_stops_subsequent_handlers() {
        let engine = ScriptEngine::new().unwrap();
        let result: String = engine
            .lua
            .load(
                r#"
                register_hook("cancel_test", function(ctx)
                    ctx.log = ctx.log .. "first;"
                    ctx.__cancelled = true
                end, 10)
                register_hook("cancel_test", function(ctx)
                    ctx.log = ctx.log .. "second;"
                end, 20)
                local result = fire_hook("cancel_test", { log = "" })
                return result.log
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(result, "first;");
    }

    #[test]
    fn test_hook_fire_with_no_handlers_returns_context_unchanged() {
        let engine = ScriptEngine::new().unwrap();
        let result: i32 = engine
            .lua
            .load(
                r#"
                local result = fire_hook("no_handlers", { value = 99 })
                return result.value
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(result, 99);
    }

    #[test]
    fn test_hook_handler_returning_nil_preserves_context() {
        let engine = ScriptEngine::new().unwrap();
        let result: i32 = engine
            .lua
            .load(
                r#"
                register_hook("nil_return", function(ctx)
                    -- modify in place but return nil
                    ctx.value = ctx.value + 5
                end)
                local result = fire_hook("nil_return", { value = 10 })
                return result.value
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(result, 15);
    }

    #[test]
    fn test_hook_handler_returning_new_table_replaces_context() {
        let engine = ScriptEngine::new().unwrap();
        let result: i32 = engine
            .lua
            .load(
                r#"
                register_hook("replace_ctx", function(ctx)
                    return { value = 999 }
                end)
                local result = fire_hook("replace_ctx", { value = 1 })
                return result.value
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(result, 999);
    }
}
