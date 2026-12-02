import { mount } from 'svelte';
import '../app.css';
import ChatWindow from './ChatWindow.svelte';

mount(ChatWindow, { target: document.getElementById('app')! });
