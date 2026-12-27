typedef union U {
    int i;
    float f;
} U;

typedef struct Inner {
    short a;
    int b;
} Inner;

typedef struct Nested {
    struct Inner in;
    union U u;
    Inner arr[2];
    unsigned a : 3;
    int b : 5;
    unsigned c : 1;
    unsigned : 4;
    int d : 12;
    int tail : 6;
    int : 0;
    char ch;
} Nested;

size_t nested_size(void);
size_t inner_size(void);
size_t union_size(void);
size_t nested_off_in(void);
size_t nested_off_u(void);
size_t nested_off_arr(void);
size_t nested_off_ch(void);
void nested_fill(Nested *n);
Nested nested_roundtrip(Nested n);
int nested_checksum(const Nested *n);
U u_make(int v);
int u_get(U u);

typedef int (*vcb_t)(const char*, ...);
int invoke_vcb(vcb_t cb);

typedef struct WithAnon {
    int head;
    union { int ai; float af; };
    struct { short ax; short ay; };
    int tail;
} WithAnon;
size_t with_anon_size(void);
void with_anon_fill(WithAnon *w);
WithAnon with_anon_round(WithAnon w);

typedef struct Bits64 {
    unsigned long long a : 40;
    long long b : 40;
    signed char s : 4;
    int z : 5;
} Bits64;
size_t bits64_size(void);
void bits64_fill(Bits64 *x);
Bits64 bits64_round(Bits64 x);
