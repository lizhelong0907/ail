#include <math.h>
#include <string.h>

typedef struct { double x; double y; } Point;
typedef struct { int a; double b; char *s; int arr[3]; } Mixed;

double point_norm(Point p) { return sqrt(p.x * p.x + p.y * p.y); }

double point_shift_norm(Point *p, double dx) {
    double x = p->x + dx;
    return sqrt(x * x + p->y * p->y);
}

Mixed mixed_roundtrip(Mixed m) {
    m.a += 1;
    m.b *= 2.0;
    m.arr[1] += 10;
    return m;
}

int apply_twice(int (*f)(int), int x) { return f(f(x)); }

char *greet(void) { return "hello from C"; }

char *call_str(char *(*f)(int), int x) { return f(x); }

long sum_arr(const int *a, int n) {
    long s = 0;
    for (int i = 0; i < n; i++) s += a[i];
    return s;
}
