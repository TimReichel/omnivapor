local m = require("omnivapor")
function Hello(a) return "hello " .. a end
return { on_load = function()
  m.add_browser_css("own.css")
  m.add_browser_js("own.js", "steamcommunity")
  local x = m.add_browser_js("own.js", ".*gone.*") ; m.remove_browser_module(x)
  m.ready()
end }
