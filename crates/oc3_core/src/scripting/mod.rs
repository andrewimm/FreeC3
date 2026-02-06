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
}
