local m = require("millennium")
function Hallo(a) return "hallo " .. a end
return { on_load = function()
  m.add_browser_css("eigen.css")
  m.add_browser_js("eigen.js", "steamcommunity")
  local x = m.add_browser_js("eigen.js", ".*weg.*") ; m.remove_browser_module(x)
  m.ready()
end }
