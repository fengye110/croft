typedef enum { IDLE=0, RUNNING=3 } State;
typedef struct {
    unsigned status;
    unsigned short head, tail;
    unsigned mode:3;
    unsigned flag:1;
    unsigned rest:28;
} Channel;
typedef union { unsigned word; unsigned char bytes[4]; } Payload;
Channel channels[3];
Channel *selected;
Payload payload;
State state;
int matrix[2][3];
__attribute__((noinline)) unsigned sample(Channel *p) {
    unsigned value=p->status;
    return value+p->head;
}
void start(void) {
    for (;;) channels[1].status=sample(selected);
}
