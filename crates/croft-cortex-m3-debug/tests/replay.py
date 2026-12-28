"""Run with python3 tests/replay.py /path/to/croft debug-adapter cortex-m3 --stdio"""
import os,base64,json,socket,struct,subprocess,sys,threading,pathlib,signal
HERE=pathlib.Path(__file__).resolve().parent
CODE=bytes.fromhex('81b00090 0098411c 40f24800 c0f60200 01600068 01b07047 80b56f46 ffe740f2 4800c0f6 02000068 fff7eaff f7e7')
def run(xml=False,wrong=False,fault=False,software=False):
    port=socket.socket()
    port.bind(('127.0.0.1',0))
    port.listen()
    transcript=[]
    def server():
        conn,_=port.accept()
        with conn:
            f=conn.makefile('rb')
            ack=True
            pc=0x8000000
            r0=0
            counter="07000000"
            names=['r%d'%i for i in range(13)]+['sp','lr','pc','xpsr','msp','psp']
            desc='<target><feature name="org.gnu.gdb.arm.m-profile">'+''.join('<reg name="%s" bitsize="32"/>'%n for n in names)+'</feature></target>'
            while True:
                b=f.read(1)
                if not b:break
                if b==b'+':continue
                if b==b'\x03':
                    transcript.append('pause')
                    reply='S02'
                else:
                    assert b==b'$',b
                    buf=b''
                    while True:
                        ch=f.read(1)
                        if ch==b'#':break
                        assert ch
                        buf+=ch
                    assert int(f.read(2),16)==sum(buf)%256
                    if ack:conn.sendall(b'+')
                    q=buf.decode()
                    transcript.append(q)
                    if q.startswith('qSupported'):reply='PacketSize=400'+(';qXfer:features:read+;QStartNoAckMode+' if xml else '')
                    elif q=='QStartNoAckMode':reply='OK';ack=False
                    elif q.startswith('qXfer:features:'):
                        off,n=[int(x,16) for x in q.split(':')[-1].split(',')]
                        reply=('m' if off+n<len(desc) else 'l')+desc[off:off+n]
                    elif q=='?':reply='S05'
                    elif q.startswith('m'):
                        a,n=[int(x,16) for x in q[1:].split(',')]
                        if a==0xe000ed00:reply='40c20f41' if wrong else '30c22f41'
                        elif a==0x8020048:reply=counter
                        elif a==0x20001000:reply='0b000000'
                        elif a==0xe000ed28:reply='00820000'
                        elif a==0xe000ed2c:reply='00000040'
                        elif a==0xe000ed38:reply='00000840'
                        elif a==0x20000fe0:reply=struct.pack('<8I',0,0,0,0,0,0,0x8000018,0x1000200).hex()
                        else:
                            assert 0x8000000<=a<0x800002e
                            reply=CODE[a-0x8000000:a-0x8000000+n].hex()
                    elif q=='g':reply=struct.pack('<19I',*([r0]+[0]*12+[0x20001000,0xfffffffd if fault else 0x800002d,pc,0x1000003 if fault else 0x1000000,0x20001000,0x20000fe0])).hex()
                    elif q.startswith('P0='):r0=int.from_bytes(bytes.fromhex(q[3:]),'little');reply='OK'
                    elif q=="M8020048,4:08000000":counter='08000000';reply='OK'
                    elif q=='qRcmd,76657273696f6e':
                        data=b'O4d33'
                        conn.sendall(b'$'+data+b'#'+b'%02x'%(sum(data)%256))
                        reply='OK'
                    elif q in ['Z1,8000018,2','z1,8000018,2','Z0,8000018,2','z0,8000018,2','Z0,8000004,2','z0,8000004,2','Z0,8000008,3','z0,8000008,3','Z2,8020048,4','z2,8020048,4','Z1,8000004,2','z1,8000004,2','Z1,8000008,3','z1,8000008,3','D']:reply='OK'
                    elif q=='c':continue
                    elif q=='s':pc+=2;reply='T05thread:1;'
                    else:raise AssertionError(q)
                data=reply.encode()
                conn.sendall(b'$')
                conn.sendall(data+b'#'+b'%02x'%(sum(data)%256))
    t=threading.Thread(target=server,daemon=True)
    t.start()
    proc=subprocess.Popen(sys.argv[1:] or ['target/debug/croft-cortex-m3-debug'],stdin=subprocess.PIPE,stdout=subprocess.PIPE)
    seq=0
    def send(cmd,**args):
        nonlocal seq
        seq+=1
        b=json.dumps(dict(type='request',seq=seq,command=cmd,arguments=args)).encode()
        proc.stdin.write(b'Content-Length: %d\r\n\r\n'%len(b)+b)
        proc.stdin.flush()
    def recv(event=None,success=True):
        while True:
            h=proc.stdout.readline()
            assert h.startswith(b'Content-Length:'),(h,transcript)
            assert proc.stdout.readline()==b'\r\n'
            v=json.loads(proc.stdout.read(int(h.split(b':')[1])))
            if event!='output' and v.get('event')=='output':continue
            if event:assert v.get('event')==event,v
            else:assert v.get('success')==success,v
            return v.get('body',{})
    def request(cmd,**args):
        send(cmd,**args)
        return recv()
    send('initialize')
    writes=xml and not fault
    send('attach',allowMonitor=True,allowSoftwareBreakpoints=software,breakpointMode='softwareRam' if software else 'hardware',loadOnAttach=False,allowMemoryWrite=writes,allowRegisterWrite=writes,target='127.0.0.1:%d'%port.getsockname()[1],program=str(HERE/'fw.elf'),registerProfile='m3-lab-v1',sourceFileMap={'/fixture':str(HERE)},memoryRegions=[
        dict(kind='ram' if software else 'flash',executable=True,start='0x8000000',length='0x1000'),dict(kind='ram',start='0x8020048',length='4'),dict(kind='ram',start='0x20000000',length='0x2000')])
    recv()
    if wrong:
        recv(success=False)
        assert transcript[-1]=='me000ed00,4'
    else:
        recv('initialized')
        b=request('setBreakpoints',source=dict(path=str(HERE/'fw.c')),breakpoints=[dict(line=3)])['breakpoints']
        assert b[0]['verified'],b
        b=request('setInstructionBreakpoints',breakpoints=[dict(instructionReference=hex(x)) for x in (0x8000004,0x8000008,0x800000a)])['breakpoints']
        assert [x['verified'] for x in b]==[True,True,False],b
        assert not request('setFunctionBreakpoints',breakpoints=[dict(name='missing_function')])['breakpoints'][0]['verified']
        assert request('setFunctionBreakpoints',breakpoints=[dict(name='start')])['breakpoints'][0]['verified']
        request('setExceptionBreakpoints',filters=[])
        request('configurationDone')
        recv()
        recv('stopped')
        stack=request('stackTrace')['stackFrames']
        assert request('evaluate',context='repl',expression='monitor version')['result']=='M3'
        assert stack[0]['name']=='inc' and stack[0]['line']==2,stack
        if not fault:assert stack[1]['name']=='start',stack
        if fault:
            result=request('evaluate',expression='fault',context='repl')['result']
            assert '0x20001004' in result and '0x40080000' in result,result
        assert request('evaluate',expression='counter')['result'].startswith('0x00000007')
        registers=request('variables',variablesReference=100)['variables']
        assert len(registers)==19
        regmap={v['name']:v['value'] for v in registers}
        assert regmap['r0']=='0x00000000 (0, 0000_0000_0000_0000_0000_0000_0000_0000)',regmap['r0']
        assert regmap['pc']=='0x08000000 (134217728, 0000_1000_0000_0000_0000_0000_0000_0000)',regmap['pc']
        frame=stack[0]['id']
        scopes={s['name']:s['variablesReference'] for s in request('scopes',frameId=frame)['scopes']}
        globals_vars=request('variables',variablesReference=scopes['Globals / Statics'])['variables']
        counter_var=next(v for v in globals_vars if v['name']=='counter')
        assert counter_var.get('evaluateName')=='counter',counter_var
        watch_eval=request('evaluate',expression=counter_var['evaluateName'],context='watch',frameId=frame)
        assert watch_eval['result'].startswith('0x00000007'),watch_eval
        assert len(request('disassemble',memoryReference='0x08000000',instructionCount=5)['instructions'])==5
        assert base64.b64decode(request('readMemory',memoryReference='0x8000000',count=4)['data'])==CODE[:4]
        send('readMemory',memoryReference='0x40080000',count=4)
        recv(success=False)
        assert request('variables',variablesReference=101)['variables'][0]['value']=='0x0000000b'
        info=request('dataBreakpointInfo',name='counter')
        assert request('setDataBreakpoints',breakpoints=[dict(dataId=info['dataId'],accessType='write')])['breakpoints'][0]['verified']
        if writes:
            request('setVariable',variablesReference=100,name='r0',value='12')
            # Registers 面板的显示值也可直接回传：写回时只取首个数值 token。
            frame=request('stackTrace')['stackFrames'][0]['id']
            ref=request('scopes',frameId=frame)['scopes'][0]['variablesReference']
            request('setVariable',variablesReference=ref,name='r0',value='0x00000000 (0, 0000_0000_0000_0000_0000_0000_0000_0000)')
            frame=request('stackTrace')['stackFrames'][0]['id']
            ref=request('scopes',frameId=frame)['scopes'][0]['variablesReference']
            regs={v['name']:v['value'] for v in request('variables',variablesReference=ref)['variables']}
            assert regs['r0'].startswith('0x00000000 '),regs['r0']
            request('writeMemory',memoryReference='0x8020048',data='CAAAAA==')
            assert request('evaluate',expression='counter')['result'].startswith('0x00000008')
        else:
            send('writeMemory',memoryReference='0x8020048',data='CAAAAA==')
            recv(success=False)
        send('writeMemory',memoryReference='0x40080000',data='CAAAAA==')
        recv(success=False)
        request('stepIn')
        recv('continued')
        recv('stopped')
        send('variables',variablesReference=100)
        recv(success=False)
        request('continue')
        recv('continued')
        request('pause')
        recv('stopped')
    request('disconnect')
    recv('terminated')
    assert proc.wait(timeout=3)==0
    t.join(1)
    port.close()
    if not wrong:
        for z in ['Z1,8000004,2','Z1,8000008,3']:
            if software:z=z.replace('Z1','Z0')
            assert transcript.count(z)==transcript.count(z.lower())>=1,transcript
        assert transcript[-1]=='D' and 'z2,8020048,4' in transcript
    print('PASS',dict(xml=xml,wrong=wrong,fault=fault,software=software),len(transcript),'transactions')
if __name__=='__main__':
    os.environ['CROFT_M3_ALLOW_WRITES']='1'
    signal.alarm(45)
    run()
    run(xml=True)
    run(wrong=True)
    run(xml=True,fault=True)
    run(software=True)
