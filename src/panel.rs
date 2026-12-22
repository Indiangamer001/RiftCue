use crate::{app::AppState,winutil::{to_wide as w,open_url,message_box}};
use serde_json::json;
use std::{ptr::{null,null_mut},sync::{Arc,OnceLock,atomic::{AtomicIsize,AtomicI32,Ordering}},cell::RefCell,collections::VecDeque};
use windows_sys::Win32::{Foundation::*,Graphics::{Gdi::*,GdiPlus::*,Dwm::DwmSetWindowAttribute},System::LibraryLoader::GetModuleHandleW,UI::{HiDpi::*,WindowsAndMessaging::*,Controls::DRAWITEMSTRUCT,Input::KeyboardAndMouse::GetFocus}};
static LOGO:OnceLock<isize>=OnceLock::new();
static APP:OnceLock<Arc<AppState>>=OnceLock::new();
static WINDOW:AtomicIsize=AtomicIsize::new(0);
static DPI:AtomicI32=AtomicI32::new(96);
const HISTORY:usize=96;
thread_local!{
 static SEEN:RefCell<String>=RefCell::new(String::new());
 static IDS:RefCell<Vec<String>>=RefCell::new(vec![]);
 static LEVELS:RefCell<VecDeque<f32>>=RefCell::new(VecDeque::from(vec![0.;HISTORY]));
}
// Colours are 0xRRGGBB.
const BG:u32=0x0a0e17;
const CARD:u32=0x131a28;
const RAISED:u32=0x1b2436;
const EDGE:u32=0x263349;
const TEXT:u32=0xf3f6fb;
const DIM:u32=0x8d9ab2;
const MINT:u32=0x3ef0b8;
const CYAN:u32=0x38bdf8;
const AMBER:u32=0xffb454;

include!("themes.rs");
const W:i32=720;
const H:i32=626;
const PRESETS:[&str;4]=["natural","subtle","balanced","aggressive"];
const ABOUT:[&str;4]=["Lightest touch","Gentle lift","Everyday play","Maximum lift"];
/// id, caption, x, y, width, height, colour behind the control
const CONTROLS:[(i32,&str,i32,i32,i32,i32,u32);16]=[
 (31,"Theme",230,27,122,38,BG),
 (10,"Power",584,26,112,40,BG),
 (11,"Natural",24,254,159,84,BG),(12,"Subtle",195,254,159,84,BG),(13,"Balanced",366,254,159,84,BG),(14,"Aggressive",537,254,159,84,BG),
 (15,"Less strength",122,372,36,32,CARD),(16,"More strength",372,372,36,32,CARD),(17,"Vehicle reduction",488,366,194,44,CARD),
 (30,"Headphones",40,470,500,40,CARD),(18,"Test L / R",552,470,128,40,CARD),
 (23,"Enhanced EQ",24,562,152,36,BG),(19,"Sound settings",188,562,133,36,BG),(20,"PUBG mixer",333,562,121,36,BG),(21,"Hide to tray",466,562,124,36,BG),(22,"Quit",602,562,94,36,BG)];
fn app()->&'static AppState{APP.get().unwrap()}
fn px(v:i32)->i32{v*DPI.load(Ordering::Relaxed)/96}
fn argb(c:u32,a:u8)->u32{(a as u32)<<24|color(c)}
fn bgr(c:u32)->u32{let c=color(c);(c&0xff)<<16|(c&0xff00)|(c>>16)}
pub fn quit_from_tray(){unsafe{
 let h=WINDOW.load(Ordering::Relaxed) as HWND;
 if h.is_null(){crate::tray::request_quit();return}
 command(h,22,0);
}}
pub fn show(){unsafe{
 let h=WINDOW.load(Ordering::Relaxed) as HWND;
 if !h.is_null(){ShowWindow(h,SW_RESTORE);SetForegroundWindow(h);refresh(h);}
}}
pub unsafe fn create(state:Arc<AppState>,icon:HICON)->Result<(),String>{
 INDEX.store(index(&state.config.get().theme) as i32,Ordering::Relaxed);
 let _=APP.set(state);
 SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_SYSTEM_AWARE);
 DPI.store(GetDpiForSystem().max(96) as i32,Ordering::Relaxed);
 let mut token=0usize;
 let input=GdiplusStartupInput{GdiplusVersion:1,DebugEventCallback:0,SuppressBackgroundThread:0,SuppressExternalCodecs:1};
 if GdiplusStartup(&mut token,&input,null_mut())!=0{return Err("Cannot start Windows graphics".into())}
 let name=w("RiftCueNative3");
 let mut wc:WNDCLASSW=std::mem::zeroed();
 wc.lpfnWndProc=Some(proc);wc.hInstance=GetModuleHandleW(null());let logo=*LOGO.get_or_init(||crate::tray::load_icon_from_ico(include_bytes!("../assets/riftcue.ico"),px(48)).unwrap_or(icon) as isize) as HICON;
 wc.hIcon=logo;
 wc.hCursor=LoadCursorW(null_mut(),IDC_ARROW);wc.lpszClassName=name.as_ptr();
 if RegisterClassW(&wc)==0{return Err("Cannot register RiftCue panel".into())}
 let style=WS_OVERLAPPED|WS_CAPTION|WS_SYSMENU|WS_MINIMIZEBOX|WS_CLIPCHILDREN;
 let mut r=RECT{left:0,top:0,right:px(W),bottom:px(H)};AdjustWindowRect(&mut r,style,0);
 let h=CreateWindowExW(0,name.as_ptr(),w("RiftCue  |  PUBG audio").as_ptr(),style,CW_USEDEFAULT,CW_USEDEFAULT,r.right-r.left,r.bottom-r.top,null_mut(),null_mut(),wc.hInstance,null());
 if h.is_null(){return Err("Cannot create RiftCue panel".into())}
 let dark:i32=1;DwmSetWindowAttribute(h,20,&dark as *const _ as *const _,4);
 WINDOW.store(h as isize,Ordering::Relaxed);
 for (id,title,x,y,width,height,_) in CONTROLS{
 let c=CreateWindowExW(0,w("BUTTON").as_ptr(),w(title).as_ptr(),WS_VISIBLE|WS_CHILD|WS_TABSTOP|BS_OWNERDRAW as u32,px(x),px(y),px(width),px(height),h,id as isize as HMENU,wc.hInstance,null());
 if c.is_null(){return Err("Cannot create audio controls".into())}
 }
 refresh(h);if !cfg!(test){ShowWindow(h,SW_SHOWNORMAL);}std::result::Result::Ok(())
}
unsafe fn refresh(h:HWND){
 let ids:Vec<_>=app().devices.read().unwrap().outputs.iter().map(|o|o.id.clone()).collect();
 IDS.with(|list|*list.borrow_mut()=ids);
 InvalidateRect(h,null(),0);
 InvalidateRect(GetDlgItem(h,30),null(),0);
}
/// Anti-aliased rounded rectangle with a vertical gradient and optional border.
unsafe fn round(dc:HDC,x:i32,y:i32,width:i32,height:i32,radius:i32,top:u32,bottom:u32,edge:Option<u32>){
 if width<=0||height<=0{return}
 let (x,y,width,height)=(px(x),px(y),px(width),px(height));
 let d=(px(radius)*2).min(width).min(height).max(1) as f32;
 let (l,t,r,b)=(x as f32,y as f32,(x+width-1) as f32,(y+height-1) as f32);
 let mut g=null_mut();GdipCreateFromHDC(dc,&mut g);GdipSetSmoothingMode(g,SmoothingModeAntiAlias);
 let mut path=null_mut();GdipCreatePath(FillModeAlternate,&mut path);
 GdipAddPathArc(path,l,t,d,d,180.,90.);GdipAddPathArc(path,r-d,t,d,d,270.,90.);
 GdipAddPathArc(path,r-d,b-d,d,d,0.,90.);GdipAddPathArc(path,l,b-d,d,d,90.,90.);
 GdipClosePathFigure(path);
 let diagonal=theme()!=7 && top!=bottom;
 let p1=Point{X:x-1,Y:y-1};let p2=Point{X:if diagonal{x+width}else{x-1},Y:y+height};
 let mut brush=null_mut();GdipCreateLineBrushI(&p1,&p2,top,bottom,WrapModeTileFlipXY,&mut brush);
 if theme()==6 && top==argb(MINT,255) && bottom==argb(CYAN,255) && !brush.is_null(){
    let stops=[0xffbb8029u32,0xffffe9a0,0xffcb9133,0xfffff0ae,0xffbc812b];
    let pos=[0f32,0.29,0.52,0.74,1.];
    GdipSetLinePresetBlend(brush,stops.as_ptr(),pos.as_ptr(),5);
 }
 GdipFillPath(g,brush.cast(),path);GdipDeleteBrush(brush.cast());
 if let Some(c)=edge{let mut pen=null_mut();GdipCreatePen1(c,px(1).max(1) as f32,UnitPixel,&mut pen);GdipDrawPath(g,pen,path);GdipDeletePen(pen);}
 GdipDeletePath(path);GdipDeleteGraphics(g);
}
unsafe fn solid(dc:HDC,x:i32,y:i32,width:i32,height:i32,radius:i32,c:u32){round(dc,x,y,width,height,radius,argb(c,255),argb(c,255),None)}
unsafe fn card(dc:HDC,x:i32,y:i32,width:i32,height:i32){
 round(dc,x,y+3,width,height,16,argb(0,70),argb(0,70),None);
 round(dc,x,y,width,height,16,argb(0x172033,255),argb(CARD,255),Some(argb(EDGE,255)));
}
unsafe fn label(dc:HDC,x:i32,y:i32,width:i32,height:i32,s:&str,size:i32,color:u32,flags:u32){
 let weight=if size>=16||size<=11{600}else{400};
 let font=CreateFontW(-px(size),0,0,0,weight,0,0,0,1,0,0,5,0,w("Segoe UI").as_ptr());
 let old=SelectObject(dc,font);SetBkMode(dc,TRANSPARENT as i32);SetTextColor(dc,bgr(color));
 let mut r=RECT{left:px(x),top:px(y),right:px(x+width),bottom:px(y+height)};
 DrawTextW(dc,w(s).as_ptr(),-1,&mut r,flags|DT_NOPREFIX|DT_END_ELLIPSIS);
 SelectObject(dc,old);DeleteObject(font);
}
unsafe fn switch(dc:HDC,x:i32,y:i32,on:bool){
 if on{round(dc,x,y,40,22,11,argb(MINT,255),argb(0x22c99a,255),None);solid(dc,x+21,y+3,16,16,8,0xffffff);}
 else{solid(dc,x,y,40,22,11,0x34425c);solid(dc,x+3,y+3,16,16,8,0xaab5c9);}
}
unsafe fn button(h:HWND,lp:isize){
 let b=&*(lp as *const DRAWITEMSTRUCT);
 let id=b.CtlID as i32;
 let Some(&(_,title,bx,by,width,height,behind))=CONTROLS.iter().find(|c|c.0==id) else {return};
 // Draw off screen, then copy once, so controls never flicker.
 let (dc_w,dc_h)=(px(width),px(height));
 let dc=CreateCompatibleDC(b.hDC);let bmp=CreateCompatibleBitmap(b.hDC,dc_w,dc_h);let old=SelectObject(dc,bmp);
 if behind==BG{backdrop(dc,bx,by,width,height)}else{solid(dc,-2,-2,width+4,height+4,0,behind);}
 let p=app().config.get().params;
 let down=b.itemState&1!=0;
 let focus=GetFocus()==GetDlgItem(h,id)&&b.itemState&0x200==0;
 let line=DT_VCENTER|DT_SINGLELINE;
 let edge=Some(argb(if focus{CYAN}else{EDGE},255));
 let face=if down{argb(0x2b3952,255)}else{argb(RAISED,255)};
 match id{
 31=>{
    round(dc,0,0,width,height,11,face,argb(CARD,255),edge);
    round(dc,10,13,12,12,6,argb(MINT,255),argb(CYAN,255),None);
    label(dc,28,0,76,height,palette().name,13,TEXT,line);
    let pen=CreatePen(PS_SOLID,px(2),bgr(DIM));let prev=SelectObject(dc,pen);
    let pts=[POINT{x:px(102),y:px(17)},POINT{x:px(107),y:px(22)},POINT{x:px(112),y:px(17)}];
    Polyline(dc,pts.as_ptr(),3);SelectObject(dc,prev);DeleteObject(pen);
 }
 10=>{
  round(dc,0,0,width,height,20,face,face,Some(argb(if p.power{MINT}else{EDGE},if focus{255}else{150})));
  switch(dc,9,9,p.power);
  label(dc,56,0,50,height,if p.power{"ON"}else{"OFF"},14,if p.power{MINT}else{DIM},line|DT_CENTER);
 }
 11..=14=>{
  let i=(id-11) as usize;let on=p.preset==PRESETS[i];
  if on{
    round(dc,0,0,width,height,14,argb(MINT,255),argb(CYAN,255),None);
    round(dc,2,2,width-4,height-4,12,argb(0x17453f,255),argb(0x122a37,255),None);
    if focus{round(dc,4,4,width-8,height-8,11,0,0,Some(argb(TEXT,140)));}
  }else if theme()==0{
    round(dc,0,0,width,height,14,argb(MINT,235),argb(CYAN,235),None);
    round(dc,1,1,width-2,height-2,13,face,argb(CARD,255),edge);
  }
  else{round(dc,0,0,width,height,14,face,argb(CARD,255),edge);}
  label(dc,14,10,width-20,22,title,16,TEXT,line);
  label(dc,14,32,width-20,18,ABOUT[i],12,if on{0x9fe9d3}else{DIM},line);
  // Strength of the preset, shown as rising bars.
  for k in 0..12{let tall=6+(k*(i as i32+1)*18)/44;solid(dc,14+k*11,76-tall,6,tall,2,if on||matches!(theme(),0|5)&&k<3+i as i32*2{accent(k as f32/11.)}else{0x3a4a68});}
 }
 15|16=>{round(dc,0,0,width,height,10,face,face,edge);label(dc,0,-2,width,height,if id==15{"−"}else{"+"},20,TEXT,line|DT_CENTER);}
 17=>{
  round(dc,0,0,width,height,12,face,face,edge);
  label(dc,14,0,130,height,"Vehicle reduction",13,TEXT,line);
  switch(dc,width-52,11,p.duck_enabled);
 }
 30=>{
  round(dc,0,0,width,height,10,face,face,edge);
  let key=app().config.get().output_device;
  let d=app().devices.read().unwrap();
  let name=d.outputs.iter().find(|o|Some(&o.id)==key.as_ref()).map(|o|format!("{}   ·   {} Hz",o.name,o.rate));
  solid(dc,16,16,8,8,4,if name.is_some(){MINT}else{AMBER});
  label(dc,34,0,width-72,height,name.as_deref().unwrap_or("Choose your headphones"),14,TEXT,line);
  let pen=CreatePen(PS_SOLID,px(2),bgr(DIM));let before=SelectObject(dc,pen);
  let points=[POINT{x:px(width-28),y:px(height/2-2)},POINT{x:px(width-22),y:px(height/2+4)},POINT{x:px(width-16),y:px(height/2-2)}];
  Polyline(dc,points.as_ptr(),3);SelectObject(dc,before);DeleteObject(pen);
 }
 18=>{round(dc,0,0,width,height,10,argb(if down{CYAN}else{MINT},255),argb(CYAN,255),if focus{Some(argb(0xffffff,255))}else{None});label(dc,0,0,width,height,title,14,if matches!(theme(),0|5){0xffffff}else{0x04131f},line|DT_CENTER);}
 _=>{round(dc,0,0,width,height,10,argb(if down{0x2b3952}else{BG},255),argb(if down{0x2b3952}else{BG},255),edge);label(dc,0,0,width,height,title,13,if id==22{0xff8f8f}else{0xc4cee0},line|DT_CENTER);}
 }
 BitBlt(b.hDC,0,0,dc_w,dc_h,dc,0,0,SRCCOPY);SelectObject(dc,old);DeleteObject(bmp);DeleteDC(dc);
}
unsafe fn draw(screen:HDC,live_only:bool){
 let dc=CreateCompatibleDC(screen);let bmp=CreateCompatibleBitmap(screen,px(W),px(H));let old=SelectObject(dc,bmp);
 if live_only{IntersectClipRect(dc,px(24),px(88),px(696),px(242));}
 backdrop(dc,0,0,W,H);
 let s=app().state_dict();let p=&s["params"];let m=&s["metrics"];
 let running=s["running"]==true;let enhanced=running&&s["engine"]["resample"]=="Enhanced";
 let power=p["power"]==true&&p["intensity"].as_f64().unwrap_or(0.)>0.;
 let err=s["error"].as_str();let cut=m["boost_db"].as_f64().unwrap_or(0.);
 let pending=app().engine.pending();
 let status=if !p["power"].as_bool().unwrap_or(false) && running{"Stopping capture"}else if !p["power"].as_bool().unwrap_or(false){"Capture off"}else if pending.is_some(){"Confirm EQ route"}else if enhanced&&!power{"Bypass · forwarding"}else if !power{"Capture off"}else if s["device_ready"]!=true{"Choose headphones"}else if err.is_some(){"Check game output"}else if s["pubg_running"]!=true{"Waiting for PUBG"}else if !running{"Connecting to PUBG"}else if m["signal_recent"]!=true{"Waiting for game audio"}else if enhanced{"Enhanced sound"}else if cut>0.{"Reducing volume"}else{"Listening"};
 let line=DT_VCENTER|DT_SINGLELINE;
 let tone=if running&&power{MINT}else{AMBER};
 if !live_only{
 if let Some(&logo)=LOGO.get(){
 static ICONS:[OnceLock<isize>;7]=[const {OnceLock::new()};7];
 let files:[&[u8];7]=[include_bytes!("../assets/skin0.ico"),include_bytes!("../assets/skin1.ico"),include_bytes!("../assets/skin2.ico"),include_bytes!("../assets/skin3.ico"),include_bytes!("../assets/skin4.ico"),include_bytes!("../assets/skin5.ico"),include_bytes!("../assets/skin6.ico")];
 let logo=if theme()==7{logo}else{*ICONS[theme()].get_or_init(||crate::tray::load_icon_from_ico(files[theme()],px(48)).map(|i|i as isize).unwrap_or(logo))};
 DrawIconEx(dc,px(24),px(22),logo as HICON,px(48),px(48),0,null_mut(),DI_NORMAL);}
 label(dc,86,18,240,34,"RiftCue",28,if matches!(theme(),3|6){MINT}else{TEXT},line);
 label(dc,87,52,240,20,"Game audio for PUBG",13,DIM,line);
 round(dc,362,30,206,32,16,argb(tone,28),argb(tone,28),Some(argb(tone,110)));
 solid(dc,378,42,8,8,4,tone);
 label(dc,396,30,166,32,status,13,tone,line);
 }

 // Live level history and readings.
 card(dc,24,88,672,150);
 label(dc,42,100,200,18,"LIVE GAME LEVEL",11,DIM,line);
 label(dc,300,100,180,18,if enhanced&&!power{"Original audio"}else if enhanced{"Footstep EQ"}else if pending.is_some(){"Awaiting approval"}else if running{"Volume only"}else{"Idle"},11,if enhanced{MINT}else{DIM},line|DT_RIGHT);
 for y in [148,176,204]{solid(dc,42,y,438,1,0,0x1f2a40);}
 LEVELS.with(|l|{
  for (i,v) in l.borrow().iter().enumerate(){
   let tall=(v*94.) as i32;let x=42+i as i32*438/HISTORY as i32;
   if tall<3{solid(dc,x,217,3,3,0,0x34476b);}
   else{round(dc,x,220-tall,3,tall,1,argb(if power{MINT}else{DIM},255),argb(if power{CYAN}else{0x4a5872},255),None);}
  }
 });
 solid(dc,498,102,1,122,0,EDGE);
 for (i,(name,k,unit)) in [("GAME PEAK","in_peak_db","dBFS"),("REDUCTION","boost_db","dB"),(if enhanced{"QUIET BOOST"}else{"SESSION MAX"},if enhanced{"lift_db"}else{"maximum_db"},"dB")].into_iter().enumerate(){
  let y=104+40*i as i32;
  label(dc,516,y,96,32,name,11,DIM,line);
  let v=m[k].as_f64().unwrap_or(0.);
  label(dc,590,y,90,32,&if running{format!("{v:.1} {unit}")}else{"—".into()},17,TEXT,line|DT_RIGHT);
 }

 if !live_only{
 if theme()!=7 {
   if let Some(i)=PRESETS.iter().position(|&key|p["preset"]==key){
     for pad in 1..=9{round(dc,24+171*i as i32-pad,254-pad,159+2*pad,84+2*pad,14+pad,argb(MINT,5),argb(CYAN,5),None);}
   }
 }
 card(dc,24,352,672,72);
 let strength=p["intensity"].as_f64().unwrap_or(0.).clamp(0.,1.);
 label(dc,42,372,76,32,"Strength",14,TEXT,line);
 solid(dc,172,385,186,6,3,0x2a3650);
 let fill=(strength*186.) as i32;
 if fill>0{round(dc,172,385,fill,6,3,argb(MINT,255),argb(CYAN,255),None);}
 if theme()==6{round(dc,172+fill-9,379,18,18,9,argb(MINT,255),argb(CYAN,255),Some(argb(MINT,255)));}
 else{solid(dc,172+fill-8,380,16,16,8,if matches!(theme(),3|5){MINT}else{0xffffff});}
 label(dc,418,372,56,32,&format!("{:.0}%",strength*100.),16,MINT,line);

 card(dc,24,438,672,112);
 label(dc,42,446,200,18,"HEADPHONES",11,DIM,line);
 let id=s["output_device"].as_str();let default=s["devices"]["windows_default"]["id"].as_str();
 let via=format!("Forwarding PUBG from {}. Use 0% to bypass EQ. Restore PUBG to your headphones before stopping.",s["engine"]["source"].as_str().unwrap_or("a second output"));
 let info=if let Some(r)=pending{format!("PUBG is on {}. Select Enhanced EQ to confirm this silent output or restore PUBG to your headphones.",r.name)}else if let Some(e)=err{e.to_string()}else if enhanced{via}else if id.is_none(){"Connect headphones or choose a physical jack. Virtual outputs are excluded.".into()}else if running{"Direct volume control. Select Enhanced EQ for setup instructions.".into()}else if default!=id{"Check the PUBG mixer. Windows uses a different output.".into()}else{"Windows default matches. RiftCue checks the PUBG session during playback.".into()};
 label(dc,42,514,638,34,&info,12,if err.is_some()||(!enhanced&&default!=id){AMBER}else{DIM},DT_WORDBREAK);
 label(dc,24,602,672,20,&format!("v{}   ·   CPU {}% of one core   ·   Capture gaps {}",crate::app::APP_VERSION,s["cpu_percent"],if s["engine"]["xruns"].is_null(){"0".into()}else{s["engine"]["xruns"].to_string()}),11,0x66738c,line|DT_CENTER);
 }
 if live_only{BitBlt(screen,px(24),px(88),px(672),px(154),dc,px(24),px(88),SRCCOPY);}
 else{BitBlt(screen,0,0,px(W),px(H),dc,0,0,SRCCOPY);}SelectObject(dc,old);DeleteObject(bmp);DeleteDC(dc);
}
/// Record one level reading and repaint only what changed. Nothing is drawn while idle.
unsafe fn tick(h:HWND){
 let s=app().state_dict();
 let running=s["running"]==true;
 let db=if running{s["metrics"]["in_peak_db"].as_f64().unwrap_or(-60.)}else{-60.};
 let moving=LEVELS.with(|l|{let mut l=l.borrow_mut();l.pop_front();l.push_back(((db+60.)/60.).clamp(0.,1.) as f32);l.iter().any(|v|*v>0.)});
 let key=format!("{}{}{}{}{}{}{}{}{}",running,s["error"],s["pubg_running"],s["output_device"],s["params"],s["engine"]["resample"],s["engine"]["xruns"],s["devices"]["windows_default"]["id"],s["metrics"]["signal_recent"]);
 let key=format!("{}{:?}",key,app().engine.pending());
 let changed=SEEN.with(|k|{let c=*k.borrow()!=key;if c{*k.borrow_mut()=key;}c});
 if changed{InvalidateRect(h,null(),0);}
 else if running||moving{let r=RECT{left:px(24),top:px(88),right:px(696),bottom:px(242)};InvalidateRect(h,&r,0);}
}
unsafe fn choose_output(h:HWND){
 let names:Vec<_>=app().devices.read().unwrap().outputs.iter().map(|o|(o.id.clone(),o.name.clone())).collect();
 let menu=CreatePopupMenu();
 let current=app().config.get().output_device;
 if names.is_empty(){AppendMenuW(menu,MF_STRING|MF_GRAYED,0,w("Connect physical stereo headphones").as_ptr());}
 for (i,(id,name)) in names.iter().enumerate(){AppendMenuW(menu,MF_STRING|if Some(id)==current.as_ref(){MF_CHECKED}else{0},i+1,w(name).as_ptr());}
 let mut r=std::mem::zeroed();GetWindowRect(GetDlgItem(h,30),&mut r);
 let n=TrackPopupMenu(menu,TPM_RETURNCMD|TPM_NONOTIFY,r.left,r.bottom+px(4),0,h,null());
 DestroyMenu(menu);
 if n>0{if let Some((id,_))=names.get(n as usize-1){if let Err(e)=app().set_devices(None,Some(&json!(id))){message_box("RiftCue",e.message(),true)}}}
}
unsafe fn command(h:HWND,id:i32,_code:u32){
 let p=app().config.get().params;
 if (id==10&&p.power || id==22) && app().engine.info_json()["resample"]=="Enhanced" {
    if MessageBoxW(h,w("Stopping capture will stop forwarding audio. Set PUBG back to your headphones first. Use 0% strength for an A/B comparison. Stop anyway?").as_ptr(),w("RiftCue").as_ptr(),MB_YESNO|MB_DEFBUTTON2|MB_ICONWARNING)!=IDYES{return}
 }
 let patch=match id{
 31=>{choose_theme(h);return},
 23=>{
    if let Some(r)=app().engine.pending(){
       let text=format!("PUBG is playing on {}. Confirm this output is silent and your selected headphones are connected. RiftCue will capture the game process tree and play it on your headphones for this session. Enable?",r.name);
       if MessageBoxW(h,w(&text).as_ptr(),w("Enable Enhanced EQ?").as_ptr(),MB_YESNO|MB_DEFBUTTON2|MB_ICONQUESTION)==IDYES && !app().engine.approve(&r){
          message_box("RiftCue","The route changed. Check PUBG mixer and try again.",false);
       }
    }else if app().engine.info_json()["resample"]=="Enhanced"{
        message_box("RiftCue","Enhanced EQ is active. Set Strength to 0% to hear original audio. Move PUBG back to your headphones to exit Enhanced mode.",false);
    }else{
       message_box("RiftCue","Turn Power on. In PUBG mixer, route only PUBG to a silent HDMI display or unused physical speaker jack. Start game audio, then select Enhanced EQ again to confirm. Keep your headphones selected in RiftCue. Without a silent output, stay in direct mode.",false);
    }
    refresh(h);return
 },
 10=>json!({"power":!p.power}),
 11..=14=>json!({"preset":PRESETS[(id-11)as usize]}),
 15|16=>json!({"intensity":((p.intensity*10.).round()+if id==15{-1.}else{1.}).clamp(0.,10.)/10.}),
 17=>json!({"duck_enabled":!p.duck_enabled}),
 18=>{if let Some(key)=app().config.get().output_device{std::thread::spawn(move||{if let Err(e)=crate::audio_engine::test_headphones(&key){message_box("RiftCue",&e,true)}});}return},
 19|20=>{open_url(if id==19{"ms-settings:sound"}else{"ms-settings:apps-volume"});return},
 21=>{ShowWindow(h,SW_HIDE);return},22=>{crate::tray::request_quit();return},
 30=>{choose_output(h);refresh(h);return},
 _=>return};
 if let Err(e)=app().update_params(&patch){message_box("RiftCue",e.message(),true)}
 for c in CONTROLS{InvalidateRect(GetDlgItem(h,c.0),null(),0);}
 refresh(h);
}
unsafe extern "system" fn proc(h:HWND,msg:u32,wp:usize,lp:isize)->isize{
 match msg{
 WM_PAINT=>{let mut ps=std::mem::zeroed();let dc=BeginPaint(h,&mut ps);let r=ps.rcPaint;draw(dc,r.top>=px(88)&&r.bottom<=px(242));EndPaint(h,&ps);},
 WM_ERASEBKGND=>return 1,
 WM_DRAWITEM=>{button(h,lp);return 1},
 WM_COMMAND=>command(h,(wp&65535)as i32,(wp>>16)as u32),
 WM_TIMER=>{if IsWindowVisible(h)!=0{tick(h);}},
 WM_DEVICECHANGE=>{if wp==7 {let _=app().refresh_devices();refresh(h);}},
 WM_SHOWWINDOW=>{if wp==0{KillTimer(h,1);}else{SetTimer(h,1,250,None);}},
 WM_SIZE if wp==SIZE_MINIMIZED as usize=>{ShowWindow(h,SW_HIDE);},
 WM_CLOSE=>{ShowWindow(h,SW_HIDE);},
 WM_ENDSESSION if wp!=0=>crate::tray::request_quit(),
 _=>return DefWindowProcW(h,msg,wp,lp)
 }0
}

#[test]
#[ignore]
fn native_panel_test(){
 unsafe{
 let path=std::env::temp_dir().join(format!("riftcue-ui-{}.json",std::process::id()));
 std::fs::write(&path,r#"{"version":1,"params":{"power":false}}"#).unwrap();
 let state=AppState::new(path.clone()).unwrap();

 assert!(!state.config.get().params.power);
 create(state.clone(),null_mut()).unwrap();
 assert_ne!(*LOGO.get().unwrap(),0);
 let h=WINDOW.load(Ordering::Relaxed) as HWND;
 assert!(!h.is_null());
 let t=std::time::Instant::now();let base=crate::winutil::process_cpu_time().unwrap();
 std::thread::sleep(std::time::Duration::from_secs(6));
 println!("Idle CPU {:.4}% of a logical core",(crate::winutil::process_cpu_time().unwrap()-base)as f64/1e5/t.elapsed().as_secs_f64());
 command(h,13,0);command(h,15,0);command(h,17,0);
 let cfg=state.config.get();assert_eq!(cfg.params.preset,"balanced");assert_eq!(cfg.params.intensity,0.9);
 assert!(!cfg.params.duck_enabled);
 let dc=CreateCompatibleDC(null_mut());
 let mut info:BITMAPINFO=std::mem::zeroed();
 info.bmiHeader.biSize=std::mem::size_of::<BITMAPINFOHEADER>() as u32;
 info.bmiHeader.biWidth=px(W);info.bmiHeader.biHeight= -px(H);
 info.bmiHeader.biPlanes=1;info.bmiHeader.biBitCount=32;
 let mut bits=null_mut();
 let bmp=CreateDIBSection(dc,&info,DIB_RGB_COLORS,&mut bits,null_mut(),0);
 assert!(!bmp.is_null());
 let old=SelectObject(dc,bmp);
 assert_eq!(theme(),7);
 assert_eq!(index("missing theme"),7);
 for i in 0..SKINS.len(){
 apply_theme(h,i);
 let menu=theme_menu();
 assert_eq!(GetMenuItemCount(menu),SKINS.len() as i32);
 assert_ne!(GetMenuState(menu,i as u32+1,MF_BYCOMMAND)&MF_CHECKED,0);
 DestroyMenu(menu);
 assert_eq!(index(&crate::config::ConfigStore::new(path.clone()).get().theme),i);
 assert_eq!(state.config.get().params,cfg.params);
 assert_eq!(state.config.get().output_device,cfg.output_device);
 draw(dc,false);
 for c in CONTROLS{assert!(!GetDlgItem(h,c.0).is_null());assert!(c.2+c.4<=W && c.3+c.5<=H);}
 for (id,_,x,y,width,height,_) in CONTROLS {
    let saved=SaveDC(dc);SetViewportOrgEx(dc,px(x),px(y),null_mut());
    let mut b:DRAWITEMSTRUCT=std::mem::zeroed();b.hDC=dc;b.hwndItem=GetDlgItem(h,id);b.CtlID=id as u32;
    b.rcItem=RECT{left:0,top:0,right:px(width),bottom:px(height)};
    button(h,&b as *const _ as isize);RestoreDC(dc,saved);
 }
 GdiFlush();
 std::fs::write(format!("target/theme-{i}.bgra"),std::slice::from_raw_parts(bits as *const u8,(px(W)*px(H)*4) as usize)).unwrap();
 }
 SelectObject(dc,old);DeleteObject(bmp);DeleteDC(dc);
 SendMessageW(h,WM_CLOSE,0,0);assert_eq!(IsWindowVisible(h),0);
 DestroyWindow(h);state.shutdown();let _=std::fs::remove_file(path);
 }}

