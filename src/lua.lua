-- Stellt Plugins die Module bereit, die sie von Millennium kennen.
local lib, ask, log, find, steam, version = ...
local native = lib.native
jit.off()

-- Die Standardausgabe gehört der Verbindung zu Omnivapor.
io.output(io.stderr)
io.stdout = io.stderr
function print(...)
  local t = {}
  for i = 1, select("#", ...) do t[i] = tostring((select(i, ...))) end
  log("info", table.concat(t, "\t"))
end

local json = lib.json
for _, n in ipairs { "encode_sparse_array", "encode_max_depth", "decode_max_depth", "encode_number_precision",
  "encode_keep_buffer", "encode_invalid_numbers", "decode_invalid_numbers" } do
  json[n] = function(...) return ... end
end
json._NAME, json._VERSION = "cjson", "2.1.0"
function json.new() return json end

local logger = {}
for _, l in ipairs { "info", "warn", "error" } do
  logger[l] = function(_, m) log(l, tostring(m)) end
end

local http = lib.http
local function with(method, options, data)
  local o = { method = method, data = data }
  for k, v in pairs(options or {}) do o[k] = v end
  return o
end
function http.get(url, o) return http.request(url, with("GET", o)) end
function http.delete(url, o) return http.request(url, with("DELETE", o)) end
function http.post(url, data, o) return http.request(url, with("POST", o, data)) end
function http.put(url, data, o) return http.request(url, with("PUT", o, data)) end

local utils = {
  sleep = native.sleep, base64_encode = native.base64_encode, base64_decode = native.base64_decode,
  read_file = native.read, getenv = native.getenv, setenv = native.setenv, exec = native.exec,
  random_seed = math.randomseed, random_int = math.random,
}
math.randomseed(native.micros() % 2147483647)
function utils.time() return math.floor(native.micros() / 1000) / 1000 end
function utils.time_ms() return math.floor(native.micros() / 1000) end
function utils.time_micro() return native.micros() end
function utils.round(n) return n < 0 and math.ceil(n - 0.5) or math.floor(n + 0.5) end
function utils.clamp(v, a, b) return math.min(math.max(v, a), b) end
function utils.sign(n) return n > 0 and 1 or n < 0 and -1 or 0 end
function utils.lerp(a, b, t) return a + t * (b - a) end
function utils.random_float(a, b)
  a, b = a or 0, b or 1
  return a + math.random() * (b - a)
end
function utils.split(s, d)
  if d == "" then return { s } end
  local out, from = {}, 1
  while true do
    local a, b = s:find(d, from, true)
    if not a then break end
    out[#out + 1] = s:sub(from, a - 1)
    from = b + 1
  end
  out[#out + 1] = s:sub(from)
  return out
end
function utils.ltrim(s) return (s:gsub("^%s+", "")) end
function utils.rtrim(s) return s:match("^(.-)%s*$") end
function utils.trim(s) return utils.rtrim(utils.ltrim(s)) end
function utils.startswith(s, p) return s:sub(1, #p) == p end
function utils.endswith(s, p) return p == "" or (#p <= #s and s:sub(-#p) == p) end
function utils.join(l, d)
  local t = {}
  for i, v in ipairs(l) do t[i] = tostring(v) end
  return table.concat(t, d)
end
function utils.contains(t, v)
  for _, x in ipairs(t) do if x == v then return true end end
  return false
end
function utils.slice(t, a, b)
  local out = {}
  for i = a, b or #t do out[#out + 1] = t[i] end
  return out
end
function utils.keys(t)
  local out = {}
  for k in pairs(t) do out[#out + 1] = k end
  return out
end
function utils.values(t)
  local out = {}
  for _, v in pairs(t) do out[#out + 1] = v end
  return out
end
function utils.merge(a, b)
  local out = {}
  for k, v in pairs(a) do out[k] = v end
  for k, v in pairs(b) do out[k] = v end
  return out
end
function utils.url_encode(s)
  return (s:gsub("[^%w%-_%.~]", function(c) return ("%%%02x"):format(c:byte()) end))
end
function utils.url_decode(s)
  return (s:gsub("%%(%x%x)", function(h) return string.char(tonumber(h, 16)) end))
end
function utils.hex_encode(s)
  return (s:gsub(".", function(c) return ("%02x"):format(c:byte()) end))
end
function utils.to_hex(n) return ("0x%x"):format(n) end
function utils.from_hex(h) return tonumber((h:gsub("^0[xX]", "")), 16) end
function utils.uuid()
  return (("xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx"):gsub("[xy]", function(c)
    return ("%x"):format(c == "x" and math.random(0, 15) or math.random(8, 11))
  end))
end
function utils.hash(s)
  local h = 5381
  for i = 1, #s do h = (h * 33 + s:byte(i)) % 4294967296 end
  return h
end
function utils.write_file(p, s) return native.write(p, s, false) end
function utils.append_file(p, s) return native.write(p, s, true) end
function utils.get_backend_path() return MILLENNIUM_PLUGIN_SECRET_BACKEND_ABSOLUTE end

local ms = { milliseconds = 1, seconds = 1000, minutes = 60000, hours = 3600000, days = 86400000 }
local function unit(u) return ms[u or "seconds"] or 1000 end
local datetime = {}
function datetime.now() return utils.time_ms() end
function datetime.unix() return math.floor(native.micros() / 1e6) end
function datetime.from_unix(s) return s * 1000 end
function datetime.to_unix(m) return m / 1000 end
function datetime.add(m, d, u) return m + d * unit(u) end
function datetime.diff(a, b, u) return (a - b) / unit(u) end
function datetime.format(m, f, utc)
  return os.date((utc and "!" or "") .. (f or "%Y-%m-%d %H:%M:%S"), math.floor(m / 1000))
end
function datetime.components(m, utc)
  local d = os.date(utc and "!*t" or "*t", math.floor(m / 1000))
  return { year = d.year, month = d.month, day = d.day, hour = d.hour, minute = d.min, second = d.sec, weekday = d.wday - 1 }
end
function datetime.create(c)
  return os.time { year = c.year, month = c.month, day = c.day, hour = c.hour or 0, min = c.minute or 0, sec = c.second or 0 } * 1000
end
function datetime.parse(s, f)
  local field = { Y = { "year", "(%d%d%d%d)" }, m = { "month" }, d = { "day" }, H = { "hour" }, M = { "min" }, S = { "sec" } }
  local names = {}
  f = (f or "%Y-%m-%d %H:%M:%S"):gsub("%%F", "%%Y-%%m-%%d"):gsub("%%T", "%%H:%%M:%%S")
  local p = f:gsub("[%-%.%+%*%?%(%)%[%]%^%$]", "%%%0"):gsub("%%(%a)", function(c)
    local x = field[c]
    if x then names[#names + 1] = x[1] return x[2] or "(%d%d?)" end
  end)
  local got = { s:match("^%s*" .. p) }
  if not got[1] or #names == 0 then return nil, "Parse failed" end
  local t = { year = 1970, month = 1, day = 1, hour = 0, min = 0, sec = 0 }
  for i, n in ipairs(names) do t[n] = tonumber(got[i]) end
  return os.time(t) * 1000
end

local listeners = {}
function __sidecar_config(key, value)
  for f, only in pairs(listeners) do
    if only == true or only == key then f(key, value) end
  end
end
local function done(v, e)
  if e then return false, e end
  return true
end
local millennium = {
  config = {
    get = function(k) return ask("config_get", { key = k }) end,
    set = function(k, v) return done(ask("config_set", { key = k, value = v })) end,
    delete = function(k) return done(ask("config_delete", { key = k })) end,
    get_all = function() return ask("config_all", {}) end,
    on_change = function(k, f)
      if not f then k, f = true, k end
      local own = function(...) return f(...) end
      listeners[own] = k
      return function() listeners[own] = nil end
    end,
  },
}
function millennium.ready() return true end
function millennium.version() return version end
function millennium.steam_path() return steam end
function millennium.get_install_path() return lib.fs.join(steam, "millennium") end
function millennium.is_plugin_enabled(n) return ask("enabled", { name = n }) == true end
function millennium.call_frontend_method(n, args) return ask("frontend", { method = n, args = args or {} }) end
function millennium.get_user_settings() end
function millennium.set_user_settings_key() end
function millennium.cmp_version(a, b)
  local function parts(v)
    local x, y, z = tostring(v):match("^v?(%d+)%.(%d+)%.(%d+)")
    return x and { tonumber(x), tonumber(y), tonumber(z) }
  end
  a, b = parts(a), parts(b)
  if not a or not b then return -2 end
  for i = 1, 3 do
    if a[i] ~= b[i] then return a[i] < b[i] and -1 or 1 end
  end
  return 0
end
local function add(css)
  return function(path, pattern)
    local id, e = ask("browser_add", { css = css, path = path, pattern = pattern or ".*" })
    if not id then log("warn", "Datei für Webseiten: " .. tostring(e)) end
    return id or 0
  end
end
millennium.add_browser_css, millennium.add_browser_js = add(true), add(false)
function millennium.remove_browser_module(id) return ask("browser_remove", { id = id }) == true end

local modules = { json = json, cjson = json, millennium = millennium, http = http, utils = utils, logger = logger,
  fs = lib.fs, regex = lib.regex, datetime = datetime }
for n, m in pairs(modules) do package.preload[n] = function() return m end end
-- Wie bei Millennium gehen die eingebauten Module vor, dann kommen die Dateien des Plugins.
table.insert(package.loaders, 2, find)
