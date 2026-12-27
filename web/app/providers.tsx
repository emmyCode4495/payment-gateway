"use client";
import {QueryClient,QueryClientProvider} from "@tanstack/react-query";
import {MotionConfig} from "motion/react";
import {useState} from "react";
export default function P({children}:{children:React.ReactNode}){const[c]=useState(()=>new QueryClient());
return <QueryClientProvider client={c}><MotionConfig reducedMotion="user">{children}</MotionConfig></QueryClientProvider>}
