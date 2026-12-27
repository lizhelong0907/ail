#include <stddef.h>
#include "ffi_nested.h"

size_t nested_size(void) { return sizeof(Nested); }
size_t inner_size(void) { return sizeof(Inner); }
size_t union_size(void) { return sizeof(U); }
size_t nested_off_in(void) { return offsetof(Nested, in); }
size_t nested_off_u(void) { return offsetof(Nested, u); }
size_t nested_off_arr(void) { return offsetof(Nested, arr); }
size_t nested_off_ch(void) { return offsetof(Nested, ch); }

void nested_fill(Nested *n) {
    n->in.a = 11; n->in.b = 22;
    n->u.i = 7;
    n->arr[0].a = 1; n->arr[0].b = 2;
    n->arr[1].a = 3; n->arr[1].b = 4;
    n->a = 5; n->b = -7; n->c = 1; n->d = -123; n->tail = -9;
    n->ch = 'Z';
}

Nested nested_roundtrip(Nested n) {
    n.in.a += 1; n.in.b += 2;
    n.u.i += 3;
    n.arr[1].b += 4;
    n.a += 1; n.b -= 1; n.c = 0; n.d += 1; n.tail -= 1;
    n.ch += 1;
    return n;
}

int nested_checksum(const Nested *n) {
    return (int)n->in.a + n->in.b * 2 + n->u.i * 3
         + n->arr[0].a * 4 + n->arr[0].b * 5
         + n->arr[1].a * 6 + n->arr[1].b * 7
         + (int)n->a * 8 + n->b * 9 + (int)n->c * 10
         + n->d * 11 + n->tail * 12 + (int)n->ch * 13;
}

U u_make(int v) { U u; u.i = v; return u; }
int u_get(U u) { return u.i; }

int invoke_vcb(vcb_t cb) { return cb("vcb", 7, 11); }

size_t with_anon_size(void) { return sizeof(WithAnon); }
void with_anon_fill(WithAnon *w) { w->head = 10; w->ai = 42; w->ax = 3; w->ay = 4; w->tail = 5; }
WithAnon with_anon_round(WithAnon w) { w.head++; w.ai++; w.ax++; w.ay++; w.tail++; return w; }

size_t bits64_size(void) { return sizeof(Bits64); }
void bits64_fill(Bits64 *x) { x->a = 0x123456789aULL; x->b = -12345678901LL; x->s = -3; x->z = -11; }
Bits64 bits64_round(Bits64 x) { x.a += 1; x.b += 2; x.s += 1; x.z -= 1; return x; }
