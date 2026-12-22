// Stable display names are also the saved identifiers. Classic handles older configs.
#[derive(Clone,Copy)]
struct Skin {name:&'static str, bg:u32, card:u32, a:u32, b:u32}
const fn skin(name:&'static str,bg:u32,card:u32,a:u32,b:u32)->Skin{Skin{name,bg,card,a,b}}
const SKINS:[Skin;8]=[
 skin("Neon Rose",0x0e0d1e,0x181a32,0xff409c,0x8035ff),
 skin("Amber",0x100e0b,0x221d16,0xffdc46,0xff8032),
 skin("Glacier",0x081328,0x10223d,0x36f5cb,0x168ce9),
 skin("Emerald",0x041714,0x092823,0x65ff98,0x0ec8a1),
 skin("Prism",0x080c17,0x14182a,0xb340ff,0x18e5fb),
 skin("Ember",0x0b0c12,0x19191e,0xff3756,0xff8354),
 skin("Royal Gold",0x100f0b,0x251f17,0xffe490,0xc88a3e),
 skin("Classic",BG,CARD,MINT,CYAN)
];
static INDEX:AtomicI32=AtomicI32::new(7);
fn index(name:&str)->usize{SKINS.iter().position(|s|s.name==name).unwrap_or(7)}
fn theme()->usize{INDEX.load(Ordering::Relaxed) as usize}
fn palette()->Skin{SKINS[theme()]}
fn blend(a:u32,b:u32,t:f32)->u32{
 let mix=|n:u32|((((a>>n)&255) as f32*(1.-t)+((b>>n)&255) as f32*t) as u32)<<n;
 mix(16)|mix(8)|mix(0)
}
fn color(c:u32)->u32{
 let p=palette();if theme()==7{return c}
 match c{
 BG=>p.bg,CARD=>p.card,RAISED=>blend(p.card,p.b,0.083),EDGE=>blend(p.card,0xc6d3ec,0.23),
 MINT=>p.a,CYAN|0x22c99a=>p.b,DIM=>blend(p.card,0xf2f5ff,0.69),
 0x172033=>blend(p.card,p.a,0.08),0x17453f=>blend(p.card,p.a,0.26),
 0x122a37=>blend(p.card,p.b,0.14),0x9fe9d3=>blend(p.a,TEXT,0.67),
 0x34425c|0x34476b|0x3a4a68|0x4a5872=>blend(p.card,blend(p.a,p.b,0.5),0.29),
 0x2a3650|0x2b3952=>blend(p.card,TEXT,0.12),0x1f2a40=>blend(p.card,TEXT,0.051),
 0x66738c=>blend(p.card,TEXT,0.6),0xc4cee0=>blend(p.card,TEXT,0.86),
 _=>c
 }
}
fn accent(t:f32)->u32{
 let p=palette();
 if theme()==6{
 let stops=[0xc08532,0xffdf86,0xfffac1,0xc38a38,0xffe28b];
 let f=t*4.;let i=(f as usize).min(3);
 blend(stops[i],stops[i+1],f-i as f32)
 }else{blend(p.a,p.b,t)}
}
thread_local!{static BACK:RefCell<(usize,Vec<u32>)>=RefCell::new((99,vec![]));}
fn artwork()->Vec<u32>{
 let p=palette();let k=theme();
 let mut buf=vec![p.bg;(W*H) as usize];
 if k==7{return buf}
 for y in 0..H{for x in 0..W{
 let u=x as f32/W as f32;let v=y as f32/H as f32;
 let spot=|a:f32,b:f32| (1.-((u-a)*(u-a)+(v-b)*(v-b))*4.).max(0.).powi(2);
 let reverse=matches!(k,3|5);
 let a=if reverse{1.}else{0.};
 let light=if k==2{0.18}else{0.12};
 let mut c=blend(p.bg,p.a,light*(spot(a,0.)+spot(1.-a,1.)));
 c=blend(c,p.b,light*(spot(1.,0.)+spot(0.,1.)));
 let ink=blend(p.a,p.b,u);
 if matches!(k,0|2|4|5) && (x%32==0||y%32==0){c=blend(c,ink,0.057);}
 if k!=6 {
 if (x>405&&y<120)||(x<265&&y>395)||(k==1&&y<150){
 let dy=((y+12)%42-21).abs();
 let dx=((x+((y+12)/42%2)*24)%48-24).abs();
 if (dx==12 && dy<14)|| (dy>=14 && (dx*7-(21-dy)*12).abs()<6){c=blend(c,ink,0.11);}
 }
 if (x<70&&y%132<60||x>630&&y%153<66)&&x%9<2&&y%9<2{c=blend(c,ink,0.17)}
 for (i,j) in [(x,y),(W-x,H-y)]{
 if i>422&&j<130{
 let d=(i-500).clamp(0,44);
 let line=j+d-52;
 if (0..41).contains(&line)&&line%8==0&&i>450+line{c=blend(c,ink,0.20)}
 if (i-458).pow(2)+(j-60).pow(2)<9 {c=blend(c,ink,0.48)}
 }
 if i<122 && (j-244-i/2).rem_euclid(9)==0 && (238..329).contains(&j){c=blend(c,ink,0.11)}
 }
 }
 buf[(y*W+x) as usize]=c;
 }}
 buf
}
unsafe fn backdrop(dc:HDC,x:i32,y:i32,width:i32,height:i32){
 BACK.with(|cache|{
 let mut cached=cache.borrow_mut();if cached.0!=theme(){*cached=(theme(),artwork());}
 let mut info:BITMAPINFO=std::mem::zeroed();
 info.bmiHeader.biSize=std::mem::size_of::<BITMAPINFOHEADER>() as u32;
 info.bmiHeader.biWidth=W;info.bmiHeader.biHeight= -H;info.bmiHeader.biPlanes=1;info.bmiHeader.biBitCount=32;
 StretchDIBits(dc,0,0,px(width),px(height),x,y,width,height,cached.1.as_ptr().cast(),&info,DIB_RGB_COLORS,SRCCOPY);
 });
}
unsafe fn theme_menu()->HMENU{
 let menu=CreatePopupMenu();if menu.is_null(){return menu}
 for (i,p) in SKINS.iter().enumerate(){
 AppendMenuW(menu,MF_STRING|if i==theme(){MF_CHECKED}else{0},i+1,w(p.name).as_ptr());
 }
 menu
}
unsafe fn choose_theme(h:HWND){
 let menu=theme_menu();if menu.is_null(){return}
 let mut r=std::mem::zeroed();GetWindowRect(GetDlgItem(h,31),&mut r);
 let n=TrackPopupMenu(menu,TPM_RETURNCMD|TPM_NONOTIFY,r.left,r.bottom+px(4),0,h,null());
 DestroyMenu(menu);
 if n>0{apply_theme(h,n as usize-1);}
}
unsafe fn apply_theme(h:HWND,i:usize){
 let Some(p)=SKINS.get(i) else{return};
 if let Err(e)=app().config.set_theme(p.name){message_box("RiftCue",&e,true);return}
 INDEX.store(i as i32,Ordering::Relaxed);
 SetWindowTextW(GetDlgItem(h,31),w(&format!("Theme {}",p.name)).as_ptr());
 InvalidateRect(h,null(),0);
 for c in CONTROLS{InvalidateRect(GetDlgItem(h,c.0),null(),0);}
}
