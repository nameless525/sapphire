// The control for fused.rs: products and sums a compiler fuses where it may, scalar and in lanes.
#ifdef FUSE
#if defined(__clang__)
#pragma clang fp contract(fast)
#elif defined(__GNUC__)
#pragma GCC optimize("fp-contract=fast")
#endif
#endif

extern "C" float control_float(float a, float b, float c) { return a * b + c; }
extern "C" double control_double(double a, double b, double c) { return c - a * b; }
extern "C" void control_lanes(float *__restrict sum, const float *__restrict a, const float *__restrict b)
{
    for (int i = 0; i < 64; ++i)
        sum[i] += a[i] * b[i];
}
