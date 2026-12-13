//! Console-only diagnostic: launches an owned test executable with --list.
//! It never opens the application UI and never attaches to an existing process.
#[cfg(windows)]
mod windows {
    use std::{ffi::c_void,os::windows::ffi::OsStrExt,path::Path,ptr};
    type Handle=*mut c_void;
    #[repr(C)]struct Startup{cb:u32,reserved:*mut u16,desktop:*mut u16,title:*mut u16,x:u32,y:u32,xsize:u32,ysize:u32,xchars:u32,ychars:u32,fill:u32,flags:u32,show:u16,reserved2:u16,reservedptr:*mut u8,input:Handle,output:Handle,error:Handle}
    #[repr(C)]struct Process{process:Handle,thread:Handle,pid:u32,tid:u32}
    #[repr(C)]struct Event{code:u32,pid:u32,tid:u32,padding:u32,data:[u64;20]}
    #[link(name="kernel32")]
    unsafe extern "system"{
        fn CreateProcessW(app:*const u16,cmd:*mut u16,pa:*mut c_void,ta:*mut c_void,inherit:i32,flags:u32,env:*mut c_void,cwd:*const u16,start:*mut Startup,process:*mut Process)->i32;
        fn WaitForDebugEvent(event:*mut Event,timeout:u32)->i32;
        fn ContinueDebugEvent(pid:u32,tid:u32,status:u32)->i32;
        fn TerminateProcess(process:Handle,exit:u32)->i32;
        fn CloseHandle(handle:Handle)->i32;
        fn GetFinalPathNameByHandleW(handle:Handle,out:*mut u16,len:u32,flags:u32)->u32;
    }
    fn wide(value:&std::ffi::OsStr)->Vec<u16>{value.encode_wide().chain(Some(0)).collect()}
    fn filename(handle:Handle)->String{let mut buf=[0u16;32768];let n=unsafe{GetFinalPathNameByHandleW(handle,buf.as_mut_ptr(),buf.len()as u32,0)}as usize;if n==0||n>=buf.len(){"<module path unavailable>".into()}else{String::from_utf16_lossy(&buf[..n])}}
    pub fn run(){
        let value=std::env::args_os().nth(1).expect("owned test executable path");let path=Path::new(&value).canonicalize().unwrap();
        let workspace=Path::new("E:\\burstpeer\\target").canonicalize().unwrap();assert!(path.starts_with(workspace));
        let app=wide(path.as_os_str());let mut cmd=wide(std::ffi::OsStr::new(&format!("\"{}\" --list",path.display())));
        let mut start:Startup=unsafe{std::mem::zeroed()};start.cb=std::mem::size_of::<Startup>()as u32;
        let mut process:Process=unsafe{std::mem::zeroed()};
        if unsafe{CreateProcessW(app.as_ptr(),cmd.as_mut_ptr(),ptr::null_mut(),ptr::null_mut(),0,0x08000001,ptr::null_mut(),ptr::null(),&mut start,&mut process)}==0{panic!("Owned debug process unavailable: {}",std::io::Error::last_os_error());}
        let mut modules=std::collections::BTreeMap::new();
        for _ in 0..2000{
            let mut event:Event=unsafe{std::mem::zeroed()};if unsafe{WaitForDebugEvent(&mut event,10000)}==0{println!("Debug wait failed: {}",std::io::Error::last_os_error());unsafe{TerminateProcess(process.process,2)};break;}
            match event.code{
                3=>{let file=event.data[0]as Handle;modules.insert(event.data[3],filename(file));if !file.is_null(){unsafe{CloseHandle(file)};}},
                6=>{let file=event.data[0]as Handle;modules.insert(event.data[1],filename(file));if !file.is_null(){unsafe{CloseHandle(file)};}},
                1=>{let code=event.data[0]as u32;let address=event.data[2];if code!=0x80000003&&code!=0x80000004{println!("Exception {code:08x} address={address:016x} first_chance={}",event.data[19]as u32);if let Some((base,name))=modules.range(..=address).next_back(){println!("Module {name} + 0x{:x}",address-base);}if event.data[19]as u32==0{unsafe{TerminateProcess(process.process,3)};unsafe{ContinueDebugEvent(event.pid,event.tid,0x80010001)};break;}unsafe{ContinueDebugEvent(event.pid,event.tid,0x80010001)};continue;}},
                5=>{println!("Owned test exited {:08x}",event.data[0]as u32);unsafe{ContinueDebugEvent(event.pid,event.tid,0x10002)};break;},
                _=>{}
            }
            unsafe{ContinueDebugEvent(event.pid,event.tid,0x10002)};
        }
        unsafe{CloseHandle(process.thread);CloseHandle(process.process);}
    }
}
fn main(){#[cfg(windows)]windows::run();}
