/* 跨 C 源码跳转测试的另一个源文件。 */

__attribute__((noinline)) unsigned board_remap(unsigned x) {
    unsigned inc(unsigned x);
    unsigned y = x ^ 0x55;
    return y + 3 + inc(x);
}
