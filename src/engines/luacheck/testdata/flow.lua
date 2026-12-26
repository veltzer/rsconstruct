local function f()
  do return 1 end
  print("unreachable")
end
local x
print(x)
if true then end
local y = 1
y = 2
return f
