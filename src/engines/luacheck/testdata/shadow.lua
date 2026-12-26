local a = 1
local a = 2
local function g(a)
  local a = a
  return a
end
print(a, g)
