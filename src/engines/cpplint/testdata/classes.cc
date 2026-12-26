// Copyright 2024 Example Project
#include <string>

class A {
  public:
  A(int x);
  A(const A& a) {};
  void f(std::string& s) const;
 private:
  int x_;
};

namespace {
int unused = 0;
}

void h() {
  char buf[10];
  sprintf(buf, "%d", 1);
  int* p = NULL;
  if (p == NULL) { return; }
  else { return; }
}
