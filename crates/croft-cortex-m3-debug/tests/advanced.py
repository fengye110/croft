"""Deterministic DAP + RSP tests using compiled ARM fixtures, no physical device."""
import socket,struct,subprocess,sys,threading,pathlib,signal,json
ROOT=pathlib.Path(__file__).resolve().parent
BASE=0x8000000

class Board:
    def __init__(self, version=4):
        self.elf=ROOT/('rich%d.elf'%version)
        data=self.elf.read_bytes()
        offset=struct.unpack_from('<I',data,32)[0]
        off,size=struct.unpack_from('<II',data,offset+40+16)
        self.code=data[off:off+size]
        self.pc=BASE
        self.ram=bytearray(8192)
        struct.pack_into('<I',self.ram,0,0x20000010)
        struct.pack_into('<IHHI',self.ram,16,0x12340001,7,9,13)
        struct.pack_into('<II6i',self.ram,40,0x4321,3,1,2,3,4,5,6)
        self.trace=[]
        self.stops=[]
        self.port=socket.socket()
        self.port.bind(('127.0.0.1',0));self.port.listen()
        self.th=threading.Thread(target=self.server,daemon=True);self.th.start()
        self.proc=subprocess.Popen(sys.argv[1:],stdin=subprocess.PIPE,stdout=subprocess.PIPE)
        self.seq=0
        self.ask('initialize')
        self.send('attach',loadOnAttach=False,target='127.0.0.1:%d'%self.port.getsockname()[1],program=str(self.elf),registerProfile='m3-lab-v1',sourceFileMap={'/fixture':str(ROOT)},memoryRegions=[
            dict(kind='flash',start=hex(BASE),length='0x1000'),dict(kind='ram',start='0x20000000',length='0x2000')])
        self.recv('initialized')
        self.ask('configurationDone');self.recv();self.recv('stopped')
    def reply(self,q):
        if q.startswith('qSupported'):return 'PacketSize=400'
        if q=='?':return 'S05'
        if q=='g':return struct.pack('<19I',*([0]*13+[0x20000100,0x800008f,self.pc,0x1000000,0x20000100,0x20001000])).hex()
        if q.startswith('m'):
            p,n=[int(i,16) for i in q[1:].split(',')]
            if p==0xe000ed00:return '30c22f41'
            if BASE<=p<BASE+len(self.code):return self.code[p-BASE:p-BASE+n].hex()
            if 0x20000000<=p<0x20002000:return self.ram[p-0x20000000:p-0x20000000+n].hex()
            raise AssertionError(q)
        if q.startswith(('Z','z','D')):return 'OK'
        if q in ('c','s'):
            self.pc=self.stops.pop(0)
            return 'T05thread:1;'
        raise AssertionError(q)
    def server(self):
        c,_=self.port.accept()
        with c:
            c.setsockopt(socket.IPPROTO_TCP,socket.TCP_NODELAY,1)
            f=c.makefile('rb')
            while True:
                t=f.read(1)
                if not t:return
                if t==b'+':continue
                assert t==b'$'
                b=b''
                while (t:=f.read(1))!=b'#':
                    assert t
                    b+=t
                assert int(f.read(2),16)==sum(b)%256
                q=b.decode();self.trace.append(q)
                d=self.reply(q).encode()
                c.sendall(b'+$'+d+b'#'+b'%02x'%(sum(d)%256))
    def send(self,cmd,**a):
        self.seq+=1
        b=json.dumps(dict(seq=self.seq,type='request',command=cmd,arguments=a)).encode()
        self.proc.stdin.write(b'Content-Length: %d\r\n\r\n'%len(b)+b);self.proc.stdin.flush()
    def recv(self,event=None,ok=True):
        while True:
            h=self.proc.stdout.readline()
            assert h.startswith(b'Content-Length:'),h
            self.proc.stdout.readline()
            v=json.loads(self.proc.stdout.read(int(h.split(b':')[1])))
            # attach 期间的操作日志以 DAP output 事件发出；非显式等 output
            # 的调用跳过它们，保持协议顺序断言不变。
            if event!='output' and v.get('event')=='output':continue
            if event:assert v.get('event')==event,v
            else:assert v.get('success')==ok,v
            return v.get('body',{})
    def ask(self,cmd,ok=True,**a):
        self.send(cmd,**a);return self.recv(ok=ok)
    def ev(self,s,ok=True):
        return self.ask('evaluate',ok=ok,expression=s,context='repl')
    def close(self):
        self.ask('disconnect');self.recv('terminated');assert self.proc.wait(timeout=3)==0
        self.th.join(1);self.port.close()
def types(version):
    b=Board(version)
    for exp,n in [('channels[1].head',7),('selected->mode',5),('selected->flag',1),('(*selected).tail',9),('payload.bytes[1]',67),('state == RUNNING',1),('matrix[1][2] + 1',7),('selected->status & 1',1),('1 || selected[99999].tail',1),('0 && (*selected).head',0),('(&channels[0] + 1)->head',7)]:
        result=b.ev(exp)['result']
        assert int(result.split()[0],0)==n,(exp,result)
    for exp in ['channels[3].head','counter++','f()','1/0','1<<32','matrix[1][3]','selected[99999].tail']:
        b.ev(exp,False)
    ref=b.ev('channels')['variablesReference']
    ch=b.ask('variables',variablesReference=ref,start=1,count=1)['variables']
    assert len(ch)==1 and ch[0]['name']=='[1]',ch
    obj=b.ask('variables',variablesReference=ch[0]['variablesReference'])['variables']
    assert len(obj)==6 and obj[1]['value']=='0x0007',obj
    frame=b.ask('stackTrace')['stackFrames'][0]['id']
    scopes={s['name']:s['variablesReference'] for s in b.ask('scopes',frameId=frame)['scopes']}
    globals_vars=b.ask('variables',variablesReference=scopes['Globals / Statics'])['variables']
    by_name={v['name']:v for v in globals_vars}
    channels=by_name['channels']
    assert channels.get('evaluateName')=='channels',channels
    elems=b.ask('variables',variablesReference=channels['variablesReference'])['variables']
    assert elems[1].get('evaluateName')=='channels[1]',elems[1]
    members=b.ask('variables',variablesReference=elems[1]['variablesReference'])['variables']
    head=next(v for v in members if v['name']=='head')
    assert head.get('evaluateName')=='channels[1].head',head
    head_result=b.ask('evaluate',expression=head['evaluateName'],context='watch',frameId=frame)['result']
    assert int(head_result.split()[0],0)==7,head_result
    selected=by_name['selected']
    assert selected.get('evaluateName')=='selected',selected
    deref=b.ask('variables',variablesReference=selected['variablesReference'])['variables'][0]
    assert deref['name']=='*' and deref.get('evaluateName')=='(*selected)',deref
    fields=b.ask('variables',variablesReference=deref['variablesReference'])['variables']
    mode=next(v for v in fields if v['name']=='mode')
    assert mode.get('evaluateName')=='(*selected).mode',mode
    mode_result=b.ask('evaluate',expression=mode['evaluateName'],context='watch',frameId=frame)['result']
    assert int(mode_result.split()[0],0)==5,mode_result
    for v in ['asm','regs','mem 0x20000000 64','help','verify']:
        assert b.ev('/m3 '+v)['result'].startswith('M3 |')
    b.ev('/m3 mem 0x40000000 4',False)
    b.close()
    print('PASS DWARF',version,'struct, union, arrays, bitfields, pointers, enum, expressions, paging, views')
if __name__=='__main__':
    signal.alarm(40)
    types(2);types(3);types(4);types(5)

def control():
    b=Board()
    def point(a,**extra):
        return dict(instructionReference=hex(BASE+a),**extra)
    def bind(points):
        return b.ask('setInstructionBreakpoints',breakpoints=points)['breakpoints']
    rules=bind([point(2,condition='selected->head == 100'),point(4,logMessage='flags {selected->mode}'),point(6,hitCondition='2')])
    assert all(x['verified'] for x in rules)
    b.stops=[BASE+2,BASE+4,BASE+6,BASE+6]
    b.ask('continue');b.recv('continued')
    assert 'flags 0x5' in b.recv('output')['output']
    assert b.recv('stopped')['hitBreakpointIds']==[rules[-1]['id']]
    assert not bind([point(6,condition='foo()')])[0]['verified']
    bind([])
    b.stops=[BASE+0x8a]
    b.ask('continue');b.recv('continued');b.recv('stopped')
    b.stops=[BASE+0x8e]
    b.ask('next');b.recv('continued');b.recv('stopped')
    assert 'Z1,800008e,2' in b.trace and 'z1,800008e,2' in b.trace,b.trace
    b.stops=[BASE]
    b.ask('continue');b.recv('continued');b.recv('stopped')
    b.stops=[BASE+0x8e]
    b.ask('stepOut');b.recv('continued');b.recv('stopped')
    assert b.trace.count('z1,800008e,2')==2,b.trace
    b.close()
    print('PASS conditional, log and hit counts, Step Over/Out temporary Z1 cleanup')
if __name__=='__main__':control()
