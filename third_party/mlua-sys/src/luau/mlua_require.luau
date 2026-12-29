
        local upvalues = ...
        local get_cache_key = upvalues.get_cache_key
        local find_current_file = upvalues.find_current_file
        local proxyrequire = upvalues.proxyrequire
        local REGISTERED_MODULES = upvalues.REGISTERED_MODULES
        local LOADER_CACHE = upvalues.LOADER_CACHE
        local error = upvalues.error
        local type = upvalues.type
        local to_lowercase = upvalues.to_lowercase
        return function(path)
            if type(path) ~= "string" then
                error("bad argument #1 to 'require' (string expected, got " .. type(path) .. ")")
            end

            -- Check if the module (path) is explicitly registered
            local maybe_result = REGISTERED_MODULES[to_lowercase(path)]
            if maybe_result ~= nil then
                return maybe_result
            end

            local loader = proxyrequire(path, find_current_file())
            local cache_key = get_cache_key()
            -- Check if the loader result is already cached
            local result = LOADER_CACHE[cache_key]
            if result ~= nil then
                return result
            end

            -- Call the loader function and cache the result
            result = loader()
            if result == nil then
                result = true
            end
            LOADER_CACHE[cache_key] = result
            return result
        end
        